import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/offline/offline_cache.dart';
import 'package:mailmux/core/providers.dart';
import 'package:mailmux/core/storage/credential_store.dart';
import 'package:mailmux/features/compose/compose_draft.dart';
import 'package:mailmux/features/compose/compose_screen.dart';
import 'package:mailmux/features/compose/recipient_field.dart';
import 'package:mailmux/features/theme/theme_controller.dart';
import 'package:mailmux/l10n/l10n.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../helpers/fakes.dart';

import 'package:mailmux/core/toast/toast_host.dart';

void main() {
  Future<List<http.Request>> pumpComposer(
    WidgetTester tester, [
    ComposeDraft draft = const ComposeDraft(),
  ]) async {
    SharedPreferences.setMockInitialValues({});
    final prefs = await SharedPreferences.getInstance();
    final reqs = <http.Request>[];
    tester.view.physicalSize = const Size(1000, 1000);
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
          httpClientProvider.overrideWithValue(
            RecordingClient((req) {
              return switch (req.url.path) {
                '/api/v1/setup' => jsonResponse({'needs_setup': false}),
                '/api/v1/auth/me' => jsonResponse(meJson()),
                '/api/v1/accounts' => jsonResponse([accountJson()]),
                '/api/v1/send' => jsonResponse({'ok': true}),
                '/api/v1/contact-groups' => jsonResponse([
                  {
                    'id': 'g1',
                    'name': 'Sea trip 2027',
                    'members': ['anna@example.org', 'maria@example.org'],
                  },
                ]),
                '/api/v1/contacts' when req.url.query.contains('q=sea') =>
                  http.Response('bad gateway', 502),
                '/api/v1/contacts' => jsonResponse([
                  {'email': 'maria@example.org', 'name': 'Maria Bianchi'},
                  {'email': 'mario@example.org', 'name': ''},
                ]),
                _ => jsonResponse({'error': 'not found'}, 404),
              };
            }, reqs),
          ),
        ],
        child: MaterialApp(
          builder: (c, child) => ToastHost(child: child!),
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          home: Builder(
            builder: (c) => Scaffold(
              body: Center(
                child: FilledButton(
                  onPressed: () => openComposer(c, draft),
                  child: const Text('open'),
                ),
              ),
            ),
          ),
        ),
      ),
    );
    await settle(tester);
    await tester.tap(find.text('open'));
    await settle(tester);
    return reqs;
  }

  Finder field(String key) => find.descendant(
    of: find.byKey(Key(key)),
    matching: find.byType(TextField),
  );

  testWidgets('suggestions come and go around the same field', (tester) async {
    await pumpComposer(tester);
    final field = find.descendant(
      of: find.byType(RecipientField).first,
      matching: find.byType(EditableText),
    );
    await tester.tap(field);
    await settle(tester);
    final state = tester.state<EditableTextState>(field);
    void kept() {
      expect(tester.state(field), same(state));
      expect(state.widget.focusNode.hasFocus, isTrue);
      expect(tester.testTextInput.hasAnyClients, isTrue);
    }

    final list = find.byKey(const Key('recipient.suggestions'));
    for (final text in ['m', '', 'ma']) {
      // As the keyboard does it: what it is connected to must still be there.
      tester.testTextInput.enterText(text);
      await settle(tester);
      expect(list, text.isEmpty ? findsNothing : findsOneWidget);
      kept();
    }
    // A picked one leaves the cursor in the field too.
    await tester.tap(find.byKey(const Key('suggest.mario@example.org')));
    await settle(tester);
    expect(list, findsNothing);
    kept();
  });

  testWidgets('send is disabled until there is a valid recipient', (
    tester,
  ) async {
    final reqs = await pumpComposer(tester);
    FilledButton send() => tester.widget<FilledButton>(
      find.ancestor(of: find.text('Send'), matching: find.byType(FilledButton)),
    );
    expect(send().onPressed, isNull);

    await tester.enterText(field('compose.to'), 'not-an-address,');
    await settle(tester);
    expect(find.byKey(const Key('chip.not-an-address')), findsOneWidget);
    expect(find.text('Check the highlighted addresses'), findsOneWidget);
    expect(send().onPressed, isNull);

    await tester.tap(
      find.descendant(
        of: find.byKey(const Key('chip.not-an-address')),
        matching: find.byIcon(Icons.clear),
      ),
    );
    await settle(tester);
    await tester.enterText(field('compose.to'), 'bob@example.org,');
    await settle(tester);
    expect(find.byKey(const Key('chip.bob@example.org')), findsOneWidget);
    expect(find.text('Check the highlighted addresses'), findsNothing);
    expect(send().onPressed, isNotNull);

    await tester.enterText(find.byKey(const Key('compose.subject')), 'Hello');
    await tester.enterText(find.byKey(const Key('compose.body')), 'Body text');
    await tester.tap(find.byKey(const Key('compose.send')));
    await settle(tester);
    final sent = reqs.singleWhere((r) => r.url.path == '/api/v1/send');
    final body = jsonDecode(sent.body) as Map<String, dynamic>;
    expect(body['to'], ['bob@example.org']);
    expect(body['account_id'], accountId);
    expect(body['subject'], 'Hello');
    expect(find.text('Message sent'), findsOneWidget);
  });

  testWidgets('reply draft is prefilled', (tester) async {
    await pumpComposer(
      tester,
      const ComposeDraft(
        accountId: accountId,
        to: ['alice@x.org'],
        subject: 'Re: Plans',
        body: '\n\n> hi',
        inReplyToMessage: 'm1',
      ),
    );
    expect(find.byKey(const Key('chip.alice@x.org')), findsOneWidget);
    expect(find.text('Re: Plans'), findsOneWidget);
    expect(find.text('Reply'), findsOneWidget);
  });

  testWidgets('groups are suggested also when people cannot be asked for', (
    tester,
  ) async {
    await pumpComposer(tester);
    await tester.tap(field('compose.to'));
    await tester.enterText(field('compose.to'), 'sea');
    await settle(tester, 8);
    expect(find.text('Sea trip 2027'), findsWidgets);
  });

  testWidgets('typing suggests contacts; Enter and taps pick them', (
    tester,
  ) async {
    final reqs = await pumpComposer(tester);
    await tester.tap(field('compose.to'));
    await tester.enterText(field('compose.to'), 'mar');
    await settle(tester, 8);
    final q = reqs.lastWhere((r) => r.url.path == '/api/v1/contacts');
    expect(q.url.queryParameters['q'], 'mar');
    expect(find.byKey(const Key('suggest.maria@example.org')), findsOneWidget);

    // Down then Enter picks the second one.
    await tester.sendKeyEvent(LogicalKeyboardKey.arrowDown);
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    await settle(tester, 4);
    expect(find.byKey(const Key('chip.mario@example.org')), findsOneWidget);
    expect(find.byKey(const Key('recipient.suggestions')), findsNothing);

    // A tap picks too, with the name; no chip from the half-typed text.
    await tester.enterText(field('compose.to'), 'mar');
    await settle(tester, 8);
    expect(find.byKey(const Key('suggest.mario@example.org')), findsNothing);
    await tester.tap(find.byKey(const Key('suggest.maria@example.org')));
    await settle(tester, 4);
    expect(
      find.byKey(const Key('chip.Maria Bianchi <maria@example.org>')),
      findsOneWidget,
    );
    expect(find.byKey(const Key('chip.mar')), findsNothing);

    await tester.enterText(find.byKey(const Key('compose.subject')), 'Hi');
    await tester.tap(find.byKey(const Key('compose.send')));
    await settle(tester);
    final sent = reqs.singleWhere((r) => r.url.path == '/api/v1/send');
    expect((jsonDecode(sent.body) as Map)['to'], [
      'mario@example.org',
      'Maria Bianchi <maria@example.org>',
    ]);
  });

  testWidgets('a group name expands into its members', (tester) async {
    final reqs = await pumpComposer(tester);
    await tester.tap(field('compose.to'));
    await tester.enterText(field('compose.to'), 'maria@example.org,');
    await settle(tester, 4);
    await tester.enterText(field('compose.to'), '2027');
    await settle(tester, 8);
    expect(find.byKey(const Key('suggest.group:g1')), findsOneWidget);
    expect(find.text('2 members'), findsOneWidget);
    await tester.tap(find.byKey(const Key('suggest.group:g1')));
    await settle(tester, 4);
    // maria was already there and is not added twice.
    expect(find.byKey(const Key('chip.maria@example.org')), findsOneWidget);
    expect(find.byKey(const Key('chip.anna@example.org')), findsOneWidget);
    expect(find.byKey(const Key('chip.2027')), findsNothing);
    expect(
      reqs.where((r) => r.url.path == '/api/v1/contact-groups'),
      hasLength(1),
    );
  });
}
