import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/api/api_client.dart';
import 'package:mailmux/core/api/api_error.dart';
import 'package:mailmux/core/offline/offline_cache.dart';
import 'package:mailmux/core/offline/offline_store.dart';
import 'package:mailmux/core/sse/sse_client.dart';
import 'package:mailmux/features/mail/offline_download.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  group('what is kept', () {
    test('mail and what the app needs around it', () {
      expect(OfflineCache.keyFor('/accounts', null), '/accounts');
      expect(OfflineCache.keyFor('/threads/x', null), '/threads/x');
      expect(
        OfflineCache.keyFor('/messages/x', {'images': 'true'}),
        '/messages/x&images=true',
      );
      // The top of a list is one entry, however many rows were asked for.
      expect(
        OfflineCache.keyFor('/threads', {'role': 'inbox', 'limit': '50'}),
        OfflineCache.keyFor('/threads', {'limit': '200', 'role': 'inbox'}),
      );
      for (final (path, query) in [
        ('/threads', {'role': 'inbox', 'before': 'x'}),
        ('/messages/x/attachments/1', null),
        ('/search', {'q': 'x'}),
        ('/admin/users', null),
        ('/auth/sessions', null),
      ]) {
        expect(OfflineCache.keyFor(path, query), null, reason: path);
      }
    });

    test('an answer that arrives after signing out is not kept', () async {
      final store = MemoryOfflineStore();
      final cache = OfflineCache(store);
      final epoch = cache.epoch;
      await cache.write('a', utf8.encode('1'), epoch);
      await cache.clear();
      await cache.write('b', utf8.encode('2'), epoch);
      expect(store.values, isEmpty);
    });

    test('nothing while turned off', () async {
      final store = MemoryOfflineStore();
      final cache = OfflineCache(store, enabled: false);
      await cache.write('a', utf8.encode('1'), cache.epoch);
      expect(store.values, isEmpty);
    });
  });

  testWidgets('turning it off in settings removes what is saved', (
    tester,
  ) async {
    final store = MemoryOfflineStore();
    await pumpApp(
      tester,
      size: const Size(1400, 4000),
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      offline: store,
      handler: (req) => switch (req.url.path) {
        '/api/v1/setup' => jsonResponse({'needs_setup': false}),
        '/api/v1/auth/me' => jsonResponse(meJson()),
        '/api/v1/accounts' => jsonResponse([accountJson()]),
        '/api/v1/threads' || '/api/v1/mailboxes' => jsonResponse([]),
        _ => jsonResponse({'error': 'not found'}, 404),
      },
    );
    expect(store.values, isNotEmpty);
    await tester.tap(find.text('Settings').first);
    await settle(tester);
    await tester.tap(find.byKey(const Key('offline.toggle')));
    await settle(tester);
    expect(store.values, isEmpty);
  });

  group('api client', () {
    late MemoryOfflineStore store;
    late int status;
    var proxy = false;
    MailmuxApi api() => MailmuxApi(
      server: Uri.parse('https://mail.example.com'),
      offline: OfflineCache(store),
      client: RecordingClient((req) {
        if (status == 0) throw http.ClientException('refused');
        return status == 200
            ? jsonResponse({'id': 'u', 'email': 'me@example.com'})
            : proxy
            ? http.Response('<html>', status)
            : jsonResponse({'error': 'x'}, status);
      }, []),
    );
    setUp(() {
      store = MemoryOfflineStore();
      status = 200;
    });

    test('answers from the device only when the server is away', () async {
      final a = api();
      status = 0;
      await expectLater(a.me(), throwsA(isA<NetworkException>()));
      status = 200;
      await a.me();
      await pumpEventQueue();
      proxy = true;
      for (final away in [0, 502, 503, 504]) {
        status = away;
        expect((await a.me()).email, 'me@example.com');
      }
      // The server is there, a mail provider is not.
      proxy = false;
      status = 502;
      await expectLater(a.me(), throwsA(isA<UpstreamException>()));
      status = 401;
      await expectLater(a.me(), throwsA(isA<UnauthorizedException>()));
      status = 500;
      await expectLater(a.me(), throwsA(isA<ServerException>()));
    });
  });

  testWidgets('reads mail never opened, after a restart, without the server', (
    tester,
  ) async {
    final store = MemoryOfflineStore();
    var up = true;
    http.Response handler(http.Request req) {
      if (!up) throw http.ClientException('refused');
      return switch (req.url.path) {
        '/api/v1/setup' => jsonResponse({'needs_setup': false}),
        '/api/v1/auth/me' => jsonResponse(meJson()),
        '/api/v1/accounts' => jsonResponse([accountJson()]),
        '/api/v1/mailboxes' => jsonResponse([]),
        '/api/v1/threads' => jsonResponse([threadJson('t1', 'Read me later')]),
        final p when p.startsWith('/api/v1/threads/') => jsonResponse([
          {
            'id': 'm1',
            'account_id': accountId,
            'thread_id': 't1',
            'subject': 'Read me later',
            'from_addr': 'alice@example.org',
            'from_name': 'Alice Rossi',
            'to_addrs': ['me@example.com'],
            'cc_addrs': [],
            'date': '2026-12-18T09:00:00Z',
            'snippet': 'x',
            'flags': [],
            'mailboxes': ['inbox:INBOX'],
          },
        ]),
        final p when p.startsWith('/api/v1/messages/') => jsonResponse({
          'text': 'Saved for the train',
          'html': null,
          'attachments': [],
        }),
        _ => jsonResponse({'error': 'not found'}, 404),
      };
    }

    const stored = {
      'server_url': 'https://mail.example.com',
      'session_token': 't',
    };
    final sse = SilentSse();
    await pumpApp(
      tester,
      handler: handler,
      stored: stored,
      offline: store,
      sse: sse,
    );
    sse.controllers.last.add(const SseOpen());
    await tester.pump();
    await tester.pump(OfflineDownload.settle);
    await settle(tester);
    expect(store.values.keys.any((k) => k.startsWith('/messages/')), isTrue);

    up = false;
    await tester.pumpWidget(const SizedBox());
    await pumpApp(tester, handler: handler, stored: stored, offline: store);
    await tester.tap(textContaining('Read me later').first);
    await settle(tester);
    expect(
      find.byWidgetPredicate(
        (w) =>
            w is SelectableText &&
            (w.data ?? w.textSpan!.toPlainText()).contains(
              'Saved for the train',
            ),
      ),
      findsWidgets,
    );
  });
}
