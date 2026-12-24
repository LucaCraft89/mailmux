import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/core/offline/offline_cache.dart';
import 'package:mailmux/core/providers.dart';
import 'package:mailmux/core/storage/credential_store.dart';
import 'package:mailmux/features/compose/compose_draft.dart';
import 'package:mailmux/features/compose/compose_screen.dart';
import 'package:mailmux/features/theme/theme_controller.dart';
import 'package:mailmux/l10n/l10n.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../helpers/fakes.dart';

import 'package:mailmux/core/toast/toast_host.dart';

/// A tiny in-memory `/drafts` server with revisions and 409s.
class DraftServer {
  final drafts = <String, Map<String, dynamic>>{};
  int _next = 1;

  /// When set, the next PUT answers 409 (another device saved).
  bool conflictOnNextPut = false;

  http.Response handle(http.Request req) {
    final p = req.url.path;
    switch (p) {
      case '/api/v1/setup':
        return jsonResponse({'needs_setup': false});
      case '/api/v1/auth/me':
        return jsonResponse(meJson());
      case '/api/v1/accounts':
        return jsonResponse([accountJson()]);
      case '/api/v1/send':
        return jsonResponse({'ok': true});
      case '/api/v1/drafts':
        if (req.method == 'POST') {
          final id = 'd${_next++}';
          final b = jsonDecode(req.body) as Map<String, dynamic>;
          drafts[id] = {...draftJson(id), ...b, 'id': id, 'revision': 1};
          return jsonResponse(drafts[id]!);
        }
        return jsonResponse(drafts.values.toList());
    }
    final m = RegExp(r'^/api/v1/drafts/([^/]+)(/send)?$').firstMatch(p);
    if (m != null) {
      final id = m.group(1)!;
      final d = drafts[id];
      if (d == null) return jsonResponse({'error': 'not found'}, 404);
      if (m.group(2) != null) {
        drafts.remove(id);
        return jsonResponse({'ok': true});
      }
      switch (req.method) {
        case 'GET':
          return jsonResponse(d);
        case 'DELETE':
          drafts.remove(id);
          return jsonResponse({'ok': true});
        case 'PUT':
          final b = jsonDecode(req.body) as Map<String, dynamic>;
          if (conflictOnNextPut || b['revision'] != d['revision']) {
            conflictOnNextPut = false;
            return jsonResponse({
              'error': 'draft is at revision ${d['revision']}',
            }, 409);
          }
          final rev = (d['revision'] as int) + 1;
          drafts[id] = {...d, ...b, 'id': id, 'revision': rev};
          return jsonResponse(drafts[id]!);
      }
    }
    return jsonResponse({'error': 'not found'}, 404);
  }
}

void main() {
  Future<List<http.Request>> pumpComposer(
    WidgetTester tester,
    DraftServer server, [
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
            RecordingClient(server.handle, reqs),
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

  Iterable<http.Request> draftWrites(List<http.Request> reqs) => reqs.where(
    (r) =>
        r.url.path.startsWith('/api/v1/drafts') &&
        !r.url.path.endsWith('/send') &&
        (r.method == 'POST' || r.method == 'PUT'),
  );

  Map<String, dynamic> body(http.Request r) =>
      jsonDecode(r.body) as Map<String, dynamic>;

  Future<void> wait(WidgetTester tester, int ms) async {
    await tester.pump(Duration(milliseconds: ms));
    await tester.pump();
  }

  testWidgets('autosave is debounced, creates, then updates with revision', (
    tester,
  ) async {
    final server = DraftServer();
    final reqs = await pumpComposer(tester, server);
    expect(draftWrites(reqs), isEmpty, reason: 'nothing typed yet');
    expect(find.byKey(const Key('compose.saveStatus')), findsNothing);

    await tester.enterText(find.byKey(const Key('compose.subject')), 'Hel');
    await wait(tester, 1500);
    await tester.enterText(find.byKey(const Key('compose.subject')), 'Hello');
    await wait(tester, 1500);
    expect(draftWrites(reqs), isEmpty, reason: 'debounced by the 2nd edit');
    await wait(tester, 600);

    final create = draftWrites(reqs).single;
    expect(create.method, 'POST');
    expect(create.url.path, '/api/v1/drafts');
    expect(body(create)['subject'], 'Hello');
    expect(body(create)['account_id'], accountId);
    expect(body(create).containsKey('revision'), isFalse);
    expect(find.text('Saved'), findsOneWidget);

    await tester.enterText(find.byKey(const Key('compose.body')), 'Body');
    await wait(tester, 2100);
    final update = draftWrites(reqs).last;
    expect(update.method, 'PUT');
    expect(update.url.path, '/api/v1/drafts/d1');
    expect(body(update)['revision'], 1);
    expect(body(update)['text'], 'Body');

    await tester.enterText(find.byKey(const Key('compose.body')), 'Body 2');
    await wait(tester, 2100);
    expect(draftWrites(reqs).length, 3);
    expect(body(draftWrites(reqs).last)['revision'], 2);
    expect(server.drafts['d1']!['text'], 'Body 2');

    // Moving the cursor without changing anything does not save.
    await tester.tap(find.byKey(const Key('compose.subject')));
    await wait(tester, 2100);
    expect(draftWrites(reqs).length, 3);
  });

  testWidgets('409 stops autosave and shows the banner; keep as new', (
    tester,
  ) async {
    final server = DraftServer();
    final reqs = await pumpComposer(tester, server);
    await tester.enterText(find.byKey(const Key('compose.subject')), 'Mine');
    await wait(tester, 2100);
    expect(server.drafts.keys, ['d1']);

    server.conflictOnNextPut = true;
    await tester.enterText(find.byKey(const Key('compose.body')), 'edit');
    await wait(tester, 2100);
    expect(find.byKey(const Key('compose.conflict')), findsOneWidget);
    expect(
      find.text('This draft was changed on another device'),
      findsOneWidget,
    );
    // Nothing typed is lost, and autosave has stopped.
    expect(find.text('edit'), findsOneWidget);
    final writes = draftWrites(reqs).length;
    await tester.enterText(find.byKey(const Key('compose.body')), 'edit more');
    await wait(tester, 2100);
    expect(draftWrites(reqs).length, writes);

    await tester.tap(find.byKey(const Key('compose.conflict.keep')));
    await wait(tester, 100);
    expect(find.byKey(const Key('compose.conflict')), findsNothing);
    final create = draftWrites(reqs).last;
    expect(create.method, 'POST');
    expect(body(create)['text'], 'edit more');
    expect(server.drafts.keys, ['d1', 'd2']);
    // The other device's draft was left alone.
    expect(server.drafts['d1']!['subject'], 'Mine');
  });

  testWidgets('409 then load newer version replaces the fields', (
    tester,
  ) async {
    final server = DraftServer();
    server.drafts['d7'] = draftJson(
      'd7',
      revision: 3,
      to: ['bob@example.org'],
      subject: 'Old',
      text: 'old text',
    );
    final reqs = await pumpComposer(
      tester,
      server,
      // We opened it at revision 2; the server is already at 3.
      ComposeDraft.fromDraft(
        Draft.fromJson({...server.drafts['d7']!, 'revision': 2}),
      ),
    );
    expect(find.text('Old'), findsOneWidget);
    server.drafts['d7'] = {
      ...server.drafts['d7']!,
      'subject': 'Newer',
      'text': 'from the phone',
    };

    await tester.enterText(find.byKey(const Key('compose.body')), 'mine');
    await wait(tester, 2100);
    final put = draftWrites(reqs).single;
    expect(put.url.path, '/api/v1/drafts/d7');
    expect(body(put)['revision'], 2);
    expect(find.byKey(const Key('compose.conflict')), findsOneWidget);

    await tester.tap(find.byKey(const Key('compose.conflict.load')));
    await wait(tester, 100);
    expect(find.byKey(const Key('compose.conflict')), findsNothing);
    expect(find.text('Newer'), findsOneWidget);
    expect(find.text('from the phone'), findsOneWidget);

    // Autosave resumes on top of revision 3.
    await tester.enterText(find.byKey(const Key('compose.body')), 'merged');
    await wait(tester, 2100);
    expect(body(draftWrites(reqs).last)['revision'], 3);
    expect(server.drafts['d7']!['revision'], 4);
  });

  testWidgets('sending a saved draft uses /drafts/{id}/send after a save', (
    tester,
  ) async {
    final server = DraftServer();
    final reqs = await pumpComposer(
      tester,
      server,
      const ComposeDraft(
        accountId: accountId,
        to: ['alice@x.org'],
        subject: 'Re: Plans',
        inReplyToMessage: 'm1',
      ),
    );
    await tester.enterText(find.byKey(const Key('compose.body')), 'Draft');
    await wait(tester, 2100);
    expect(body(draftWrites(reqs).single)['in_reply_to_message'], 'm1');

    await tester.enterText(find.byKey(const Key('compose.body')), 'Final');
    await tester.tap(find.byKey(const Key('compose.send')));
    await settle(tester);
    final last = draftWrites(reqs).last;
    expect(last.method, 'PUT');
    expect(body(last)['text'], 'Final');
    expect(body(last)['in_reply_to_message'], 'm1');
    expect(reqs.any((r) => r.url.path == '/api/v1/drafts/d1/send'), isTrue);
    expect(reqs.any((r) => r.url.path == '/api/v1/send'), isFalse);
    expect(find.text('Message sent'), findsOneWidget);
    expect(server.drafts, isEmpty);
  });

  testWidgets('discard deletes the draft after confirming', (tester) async {
    final server = DraftServer();
    final reqs = await pumpComposer(tester, server);
    await tester.enterText(find.byKey(const Key('compose.subject')), 'Temp');
    await wait(tester, 2100);
    expect(server.drafts, hasLength(1));

    await tester.tap(find.byKey(const Key('compose.discard')));
    await settle(tester);
    expect(find.text('Delete this draft? This cannot be undone.'), findsOne);
    await tester.tap(find.byKey(const Key('compose.discard.confirm')));
    await settle(tester);
    expect(
      reqs.any(
        (r) => r.method == 'DELETE' && r.url.path == '/api/v1/drafts/d1',
      ),
      isTrue,
    );
    expect(server.drafts, isEmpty);
    expect(find.byType(ComposeScreen), findsNothing);
    expect(find.text('Draft discarded'), findsOneWidget);
  });

  testWidgets('leaving the composer saves pending edits', (tester) async {
    final server = DraftServer();
    final reqs = await pumpComposer(tester, server);
    await tester.enterText(find.byKey(const Key('compose.subject')), 'Later');
    await wait(tester, 500);
    expect(draftWrites(reqs), isEmpty);
    Navigator.of(tester.element(find.byType(ComposeScreen))).pop();
    await settle(tester);
    expect(find.byType(ComposeScreen), findsNothing);
    expect(body(draftWrites(reqs).single)['subject'], 'Later');
  });
}
