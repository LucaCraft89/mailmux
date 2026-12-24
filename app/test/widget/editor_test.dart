import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/prefs/ui_prefs.dart';
import 'package:mailmux/core/offline/offline_cache.dart';
import 'package:mailmux/core/providers.dart';
import 'package:mailmux/core/storage/credential_store.dart';
import 'package:mailmux/features/compose/body_editor.dart';
import 'package:mailmux/features/compose/compose_draft.dart';
import 'package:mailmux/features/compose/compose_screen.dart';
import 'package:mailmux/features/compose/file_intake.dart';
import 'package:mailmux/features/theme/theme_controller.dart';
import 'package:mailmux/l10n/l10n.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../helpers/fakes.dart';

const upId = '01a28a65-45b3-7668-96f1-1906008fe8c9';

void main() {
  late List<http.Request> reqs;

  Future<void> pump(WidgetTester tester, {String? defaultFormat}) async {
    SharedPreferences.setMockInitialValues(
      cachedPrefs({
        'sending': {'undo_secs': 0, 'format': ?defaultFormat},
      }),
    );
    final prefs = await SharedPreferences.getInstance();
    reqs = [];
    tester.view.physicalSize = const Size(1100, 1200);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      ProviderScope(
        overrides: [
          sharedPreferencesProvider.overrideWithValue(prefs),
          credentialStoreProvider.overrideWithValue(
            MemoryCredentialStore({
              'server_url': 'https://mail.example.com',
              'session_token': 'tok',
            }),
          ),
          offlineStoreProvider.overrideWithValue(null),
          sseClientProvider.overrideWithValue(SilentSse()),
          filePickerProvider.overrideWithValue(
            ({required images}) async => [
              PickedFile(
                images ? 'cat.png' : 'notes.pdf',
                Uint8List.fromList([1, 2, 3]),
                images ? 'image/png' : 'application/pdf',
              ),
            ],
          ),
          httpClientProvider.overrideWithValue(
            RecordingClient((req) {
              return switch (req.url.path) {
                '/api/v1/setup' => jsonResponse({'needs_setup': false}),
                '/api/v1/auth/me' => jsonResponse(meJson()),
                '/api/v1/accounts' => jsonResponse([accountJson()]),
                '/api/v1/send' => jsonResponse({'ok': true}),
                '/api/v1/uploads' => jsonResponse({
                  'id': req.url.queryParameters['filename'] == 'cat.png'
                      ? upId
                      : '01a28a65-45b3-7668-96f1-1906008fe8ca',
                  'filename': req.url.queryParameters['filename'],
                  'content_type': req.headers['content-type'],
                  'size': req.bodyBytes.length,
                  'created_at': '2026-12-19T10:00:00Z',
                }),
                // No drafts on this server: sends go straight to /send.
                _ => jsonResponse({'error': 'not found'}, 404),
              };
            }, reqs),
          ),
        ],
        child: MaterialApp(
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          // Watching the synced prefs signs in and loads them, as the app
          // shell does before any composer opens.
          home: Consumer(
            builder: (c, ref, _) {
              ref.watch(uiPrefsProvider);
              return Scaffold(
                body: Center(
                  child: FilledButton(
                    onPressed: () => openComposer(
                      c,
                      const ComposeDraft(
                        to: ['bob@example.org'],
                        subject: 'Hi',
                      ),
                    ),
                    child: const Text('open'),
                  ),
                ),
              );
            },
          ),
        ),
      ),
    );
    await settle(tester);
    await tester.tap(find.text('open'));
    await settle(tester);
  }

  TextField body(WidgetTester tester) =>
      tester.widget<TextField>(find.byKey(const Key('compose.body')));

  testWidgets('toolbar formats Markdown; images and files upload and send', (
    tester,
  ) async {
    await pump(tester);
    expect(find.text('Markdown'), findsOneWidget);

    await tester.enterText(find.byKey(const Key('compose.body')), 'Hello ');
    await tester.tap(find.byKey(const Key('fmt.bold')));
    await settle(tester, 4);
    expect(body(tester).controller!.text, 'Hello **bold**');

    // Inline image: uploaded, then referenced at the cursor.
    final c = body(tester).controller!;
    c.selection = TextSelection.collapsed(offset: c.text.length);
    await tester.tap(find.byKey(const Key('fmt.image')));
    await settle(tester);
    final up = reqs.firstWhere((r) => r.url.path == '/api/v1/uploads');
    expect(up.url.queryParameters['filename'], 'cat.png');
    expect(up.headers['content-type'], 'image/png');
    expect(c.text, endsWith('![cat.png](upload:$upId)'));
    expect(find.byKey(const Key('attachment.$upId')), findsOneWidget);

    // A plain attachment.
    await tester.tap(find.byKey(const Key('fmt.attach')));
    await settle(tester);
    expect(textContaining('notes.pdf'), findsWidgets);

    // Preview swaps the field for the rendered view.
    await tester.ensureVisible(find.text('Preview'));
    await tester.tap(find.text('Preview'));
    await settle(tester);
    expect(find.byKey(const Key('compose.preview')), findsOneWidget);
    expect(find.byKey(const Key('compose.body')), findsNothing);
    await tester.ensureVisible(find.text('Write'));
    await tester.tap(find.text('Write'));
    await settle(tester);

    await tester.tap(find.byKey(const Key('compose.send')));
    await settle(tester);
    final sent = jsonDecode(
      reqs.singleWhere((r) => r.url.path == '/api/v1/send').body,
    ) as Map<String, dynamic>;
    expect(sent['html'], contains('<strong>bold</strong>'));
    expect(sent['html'], contains('cid:$upId@mailmux'));
    expect(sent['text'], 'Hello **bold**[cat.png]');
    expect(sent['format'], 'markdown');
    expect(sent['source'], contains('upload:$upId'));
    final atts = (sent['attachments'] as List).cast<Map<String, dynamic>>();
    expect(atts.map((a) => (a['filename'], a['inline'])), [
      ('cat.png', true),
      ('notes.pdf', false),
    ]);
  });

  testWidgets('removing an inline image takes it out of the text', (
    tester,
  ) async {
    await pump(tester);
    await tester.tap(find.byKey(const Key('fmt.image')));
    await settle(tester);
    expect(body(tester).controller!.text, contains('upload:$upId'));
    await tester.tap(
      find.descendant(
        of: find.byKey(const Key('attachment.$upId')),
        matching: find.byTooltip('Remove'),
      ),
    );
    await settle(tester);
    expect(body(tester).controller!.text, isNot(contains('upload:')));
    expect(find.byKey(const Key('attachment.$upId')), findsNothing);
  });

  testWidgets('pasted or dropped files: images inline, others attached', (
    tester,
  ) async {
    await pump(tester);
    double dropOpacity() => tester
        .widget<AnimatedOpacity>(find.byKey(const Key('compose.dropZone')))
        .opacity;
    expect(dropOpacity(), 0);
    FileIntake.instance.dragging(true);
    await tester.pump();
    expect(dropOpacity(), 1);

    FileIntake.instance.deliver([
      PickedFile('cat.png', Uint8List.fromList([1]), 'image/png'),
      PickedFile('notes.pdf', Uint8List.fromList([2]), 'application/pdf'),
    ]);
    await settle(tester);
    expect(dropOpacity(), 0);
    expect(body(tester).controller!.text, contains('![cat.png](upload:$upId)'));
    expect(body(tester).controller!.text, isNot(contains('notes.pdf')));
    expect(find.byKey(const Key('attachment.$upId')), findsOneWidget);
    expect(textContaining('notes.pdf'), findsWidgets);
  });

  testWidgets('plain text hides formatting and sends no HTML', (tester) async {
    await pump(tester);
    await tester.tap(find.byKey(const Key('fmt.format')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('fmt.format.plain')).last);
    await settle(tester);
    expect(find.byKey(const Key('fmt.bold')), findsNothing);
    expect(find.byKey(const Key('fmt.attach')), findsOneWidget);
    await tester.enterText(find.byKey(const Key('compose.body')), 'a *b*');
    await tester.tap(find.byKey(const Key('compose.send')));
    await settle(tester);
    final sent = jsonDecode(
      reqs.singleWhere((r) => r.url.path == '/api/v1/send').body,
    ) as Map<String, dynamic>;
    expect(sent.containsKey('html'), isFalse);
    expect(sent['text'], 'a *b*');
    expect(sent['format'], 'plain');
  });

  testWidgets('new mail starts in the default format from settings', (
    tester,
  ) async {
    await pump(tester, defaultFormat: 'plain');
    expect(find.byKey(const Key('fmt.bold')), findsNothing);
    await tester.enterText(find.byKey(const Key('compose.body')), 'a *b*');
    await tester.tap(find.byKey(const Key('compose.send')));
    await settle(tester);
    final sent = jsonDecode(
      reqs.singleWhere((r) => r.url.path == '/api/v1/send').body,
    ) as Map<String, dynamic>;
    expect(sent['format'], 'plain');
  });
}
