import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/api/api_client.dart';
import 'package:mailmux/core/api/http_date.dart';
import 'package:mailmux/core/offline/offline_cache.dart';
import 'package:mailmux/core/offline/offline_store.dart';
import 'package:mailmux/core/offline/pending_actions.dart';
import 'package:mailmux/core/sse/sse_client.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../helpers/fakes.dart';

void main() {
  test('reads the server\'s clock', () {
    expect(
      parseHttpDate('Thu, 24 Dec 2026 10:45:07 GMT'),
      DateTime.utc(2026, 12, 24, 10, 45, 7),
    );
    expect(parseHttpDate('soon'), null);
    expect(parseHttpDate(null), null);
  });

  group('lists show what is waiting', () {
    late PendingActions p;
    setUp(() => p = PendingActions());
    List<Object?> list(String role, [int unread = 2]) => p.overlay(
      '/threads',
      {'role': role},
      [threadJson('t1', 'One', unread: unread), threadJson('t2', 'Two')],
    ) as List;
    List<Object?> ids(String role) => [
      for (final r in list(role)) (r as Map)['id'],
    ];
    void act(String op, {bool stays = false}) => p.add('/threads/actions', {
      'thread_ids': ['t1'],
      'op': op,
    }, stays: stays);

    test('moved, and undone', () {
      expect(ids('inbox'), ['t1', 't2']);
      act('archive');
      expect(ids('inbox'), ['t2']);
      expect(ids('archive'), ['t1', 't2']);
      expect(ids('sent'), ['t1', 't2']);
      act('inbox');
      expect(ids('inbox'), ['t1', 't2']);
      act('trash');
      expect(ids('sent'), ['t2']);
    });

    test('an Outlook category moves nothing', () {
      act('move', stays: true);
      expect(ids('inbox'), ['t1', 't2']);
      act('move');
      expect(ids('inbox'), ['t2']);
    });

    test('snoozed', () {
      p.add('/threads/snooze', {
        'thread_ids': ['t1'],
        'until': '2027-01-01T08:00:00Z',
      });
      expect(ids('inbox'), ['t2']);
      p.add('/threads/snooze', {
        'thread_ids': ['t1'],
        'until': null,
      });
      expect(ids('inbox'), ['t1', 't2']);
    });

    test('muted', () {
      void mute(bool on) => p.add('/threads/mute', {
        'thread_ids': ['t1'],
        'muted': on,
      });
      mute(true);
      expect(ids('inbox'), ['t2']);
      expect((list('sent').first as Map)['muted'], true);
      mute(false);
      act('inbox');
      expect(ids('inbox'), ['t1', 't2']);
      expect((list('inbox').first as Map)['muted'], false);
    });

    test('read and starred', () {
      p.add('/messages/m1/flags', {'seen': true}, thread: 't1');
      expect((list('inbox').first as Map)['unread_count'], 1);
      p.add('/threads/t1/flags', {'seen': true});
      p.add('/threads/t1/flags', {'flagged': true});
      final row = list('inbox').first as Map;
      expect((row['unread_count'], row['flagged']), (0, true));
      p.add('/threads/t1/flags', {'seen': false});
      final messages = p.overlay('/threads/t1', null, [
        {'id': 'm1', 'is_seen': false, 'is_flagged': false},
        {'id': 'm2', 'is_seen': true, 'is_flagged': false},
      ]) as List;
      expect(messages, [
        {'id': 'm1', 'is_seen': true, 'is_flagged': false},
        {'id': 'm2', 'is_seen': false, 'is_flagged': true},
      ]);
    });

    test('survives a restart', () {
      String? saved;
      p = PendingActions(save: (s) => saved = s);
      act('archive');
      p = PendingActions(saved: saved, save: (s) => saved = s);
      expect(ids('inbox'), ['t2']);
      p.clear();
      expect(saved, null);
    });
  });

  test(
    'sends in order, once the server is back; drops what it refuses',
    () async {
      final requests = <http.Request>[];
      var up = false;
      final cache = OfflineCache(MemoryOfflineStore());
      final api = MailmuxApi(
        server: Uri.parse('https://mail.example.com'),
        offline: cache,
        client: RecordingClient((req) {
          if (!up) throw http.ClientException('refused');
          return switch (req.url.path) {
            '/api/v1/threads/gone/flags' => jsonResponse({'error': 'x'}, 404),
            '/api/v1/threads/bad/flags' => jsonResponse({'error': 'x'}, 400),
            _ => jsonResponse({'ok': true}),
          };
        }, requests),
      );
      for (final id in ['a', 'gone', 'bad', 'b']) {
        await api.setThreadFlags(id, seen: true);
      }
      expect(cache.pending.length, 4);
      expect(await api.sendPending(), 0);
      expect(cache.pending.length, 4);
      up = true;
      requests.clear();
      expect(await api.sendPending(), 1);
      expect(cache.pending.isEmpty, isTrue);
      expect(requests.map((r) => r.url.pathSegments[3]), [
        'a',
        'gone',
        'bad',
        'b',
      ]);
    },
  );

  testWidgets('archives without the server and catches up', (tester) async {
    final store = MemoryOfflineStore();
    final requests = <http.Request>[];
    var up = true;
    http.Response handler(http.Request req) {
      if (!up) throw http.ClientException('refused');
      return switch (req.url.path) {
        '/api/v1/setup' => jsonResponse({'needs_setup': false}),
        '/api/v1/auth/me' => jsonResponse(meJson()),
        '/api/v1/accounts' => jsonResponse([accountJson()]),
        '/api/v1/mailboxes' => jsonResponse([]),
        '/api/v1/threads' => http.Response(
          jsonEncode([threadJson('t1', 'Old news'), threadJson('t2', 'Keep')]),
          200,
          headers: {'date': 'Thu, 24 Dec 2026 10:45:07 GMT'},
        ),
        '/api/v1/threads/t1' => jsonResponse([
          {
            'id': 'm1',
            'account_id': accountId,
            'thread_id': 't1',
            'subject': 'Old news',
            'from_addr': 'alice@example.org',
            'date': '2026-12-18T09:00:00Z',
            'is_seen': true,
            'mailboxes': ['inbox:INBOX'],
          },
        ]),
        '/api/v1/threads/actions' => jsonResponse({
          'changed': 1,
          'skipped': <Object>[],
        }),
        _ => jsonResponse({'error': 'not found'}, 404),
      };
    }

    const stored = {
      'server_url': 'https://mail.example.com',
      'session_token': 't',
    };
    await pumpApp(tester, handler: handler, stored: stored, offline: store);
    await tester.tap(textContaining('Old news').first);
    await settle(tester);
    up = false;
    await tester.tap(find.byKey(const Key('action.archive')).first);
    await settle(tester);
    expect(
      textContaining('Will be done when the server is back'),
      findsWidgets,
    );
    expect(textContaining('Old news'), findsNothing);

    // Closed and opened again, still without the server.
    final waiting = (await SharedPreferences.getInstance()).getString(
      'offline_pending',
    )!;
    await tester.pumpWidget(const SizedBox());
    final sse = SilentSse();
    await pumpApp(
      tester,
      handler: handler,
      requests: requests,
      stored: stored,
      offline: store,
      sse: sse,
      initialPrefs: {'offline_pending': waiting},
    );
    expect(textContaining('Keep'), findsWidgets);
    expect(textContaining('Old news'), findsNothing);

    up = true;
    sse.controllers.last.add(const SseOpen());
    await settle(tester);
    final sent = requests.where((r) => r.url.path.endsWith('/actions')).last;
    expect(jsonDecode(sent.body), {
      'thread_ids': ['t1'],
      'op': 'archive',
      'as_of': '2026-12-24T10:45:07.000Z',
    });
    await tester.pump(const Duration(seconds: 6));
    await settle(tester);
  });
}
