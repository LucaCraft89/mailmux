import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/api/api_client.dart';
import 'package:mailmux/core/api/api_error.dart';
import 'package:mailmux/core/offline/letters.dart';
import 'package:mailmux/core/offline/offline_cache.dart';
import 'package:mailmux/core/offline/offline_store.dart';
import 'package:mailmux/core/sse/sse_client.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../helpers/fakes.dart';

Letter letter(
  String id, {
  bool send = true,
  DateTime? sendAt,
  String? draftId,
  int minute = 0,
}) => Letter(
  id: id,
  savedAt: DateTime.utc(2026, 12, 24, 10, minute),
  content: {
    'account_id': 'a',
    'to': ['x@y.z'],
    'subject': id,
  },
  send: send,
  sendAt: sendAt,
  draftId: draftId,
  revision: draftId == null ? null : 3,
);

void main() {
  test('makes proper ids', () {
    final re = RegExp(
      r'^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$',
    );
    expect(newUuid(), matches(re));
    expect(newUuid(), isNot(newUuid()));
  });

  test('kept for the user who wrote them, across restarts', () {
    final saved = <String, String>{};
    void save(String id, String? s) =>
        s == null ? saved.remove(id) : saved[id] = s;
    final a = Letters(save: save)..user = 'u1';
    a.put(letter('one'));
    final b = Letters(saved: [...saved.values, '{broken'], save: save);
    expect(b.all, isEmpty);
    b.user = 'u2';
    expect(b.all, isEmpty);
    b.user = 'u1';
    expect(b.all.single.send, isTrue);
    expect(b.waiting, 1);
    b.clear();
    expect(saved, isEmpty);
  });

  test('taken back: a new id only if it may have arrived', () {
    final l = Letters();
    l.put(letter('fresh'));
    expect(l.take('fresh')!.id, 'fresh');
    expect(l.waiting, 0);
    expect(l.due, isEmpty); // being edited
    l.put(letter('tried').asTried());
    final t = l.take('tried')!;
    expect(t.id, isNot('tried'));
    expect(t.replaces, ['tried']);
    expect(l['tried'], null);
    l.put(letter('busy'));
    l.sending = 'busy';
    expect(l.take('busy'), null);
  });

  group('handing in', () {
    late List<http.Request> requests;
    late OfflineCache cache;
    http.Response Function(http.Request) answer = (_) => jsonResponse({});
    late MailmuxApi api;
    setUp(() {
      requests = [];
      cache = OfflineCache(MemoryOfflineStore());
      api = MailmuxApi(
        server: Uri.parse('https://mail.example.com'),
        offline: cache,
        client: RecordingClient((r) => answer(r), requests),
      );
    });
    List<String> calls() => [
      for (final r in requests)
        '${r.method} ${r.url.path.replaceFirst('/api/v1', '')}',
    ];

    test('a lost answer: the same id again', () async {
      answer = (_) => throw http.ClientException('gone');
      cache.letters.put(letter('one'));
      expect(await api.sendLetters(), (0, 0));
      answer = (_) => jsonResponse({'ok': true, 'outbox_id': 'q'});
      expect(await api.sendLetters(), (1, 0));
      expect(calls(), ['POST /send', 'POST /send']);
      for (final r in requests) {
        expect((jsonDecode(r.body) as Map)['client_id'], 'one');
      }
      expect(cache.letters.all, isEmpty);
    });

    test('scheduled: long past becomes a draft, just past goes', () async {
      answer = (_) => jsonResponse({'ok': true});
      final now = DateTime.now();
      cache.letters
        ..put(letter('old', sendAt: now.subtract(const Duration(hours: 2))))
        ..put(
          letter(
            'due',
            sendAt: now.subtract(const Duration(minutes: 5)),
            minute: 1,
          ),
        )
        ..put(
          letter('later', sendAt: now.add(const Duration(days: 1)), minute: 2),
        );
      expect(await api.sendLetters(), (2, 1));
      final bodies = [for (final r in requests) jsonDecode(r.body) as Map];
      expect(bodies.map((b) => b['client_id']), ['due', 'later']);
      expect(bodies[0].containsKey('send_at'), isFalse);
      expect(bodies[1].containsKey('send_at'), isTrue);
      expect(cache.letters.all.single.send, isFalse);
    });

    test('refused: a draft again, and nothing is lost', () async {
      answer = (_) => jsonResponse({'error': 'already_sent'}, 409);
      cache.letters.put(letter('one'));
      expect(await api.sendLetters(), (0, 1));
      final l = cache.letters.all.single;
      expect(l.send, isFalse);
      expect(l.replaces, isEmpty);
      expect(l.content['subject'], 'one');
    });

    test('drafts: update, else a new one beside the other', () async {
      answer = (r) => r.method == 'PUT'
          ? jsonResponse({'error': 'conflict'}, 409)
          : jsonResponse({'id': 'd2', 'revision': 1});
      cache.letters.put(letter('one', send: false, draftId: 'd1'));
      expect(await api.sendLetters(), (0, 0));
      expect(calls(), ['PUT /drafts/d1', 'POST /drafts']);
      expect(cache.letters.all, isEmpty);
    });

    test('the draft of a sent one goes, unless changed since', () async {
      var revision = 3;
      answer = (r) => jsonResponse({'id': 'd1', 'revision': revision});
      cache.letters.put(letter('one', draftId: 'd1'));
      await api.sendLetters();
      expect(calls(), ['POST /send', 'GET /drafts/d1', 'DELETE /drafts/d1']);
      requests.clear();
      revision = 4;
      cache.letters.put(letter('two', draftId: 'd1'));
      await api.sendLetters();
      expect(calls(), ['POST /send', 'GET /drafts/d1']);
    });

    test('waits its turn while in a composer', () async {
      answer = (_) => jsonResponse({'id': 'd', 'revision': 1});
      cache.letters
        ..open('one')
        ..put(letter('one', send: false));
      await api.sendLetters();
      expect(requests, isEmpty);
      cache.letters.close('one');
      await api.sendLetters();
      expect(calls(), ['POST /drafts']);
    });

    test('still an error without offline storage', () async {
      final plain = MailmuxApi(
        server: Uri.parse('https://mail.example.com'),
        client: RecordingClient((_) => throw http.ClientException('x'), []),
      );
      expect(await plain.sendLetters(), (0, 0));
      expect(plain.outbox(), throwsA(isA<NetworkException>()));
    });
  });

  testWidgets('writes and sends without the server', (tester) async {
    final requests = <http.Request>[];
    final sse = SilentSse();
    var up = true;
    await pumpApp(
      tester,
      handler: (req) {
        if (!up) throw http.ClientException('refused');
        return switch (req.url.path) {
          '/api/v1/setup' => jsonResponse({'needs_setup': false}),
          '/api/v1/auth/me' => jsonResponse(meJson()),
          '/api/v1/accounts' => jsonResponse([accountJson()]),
          '/api/v1/threads' ||
          '/api/v1/drafts' ||
          '/api/v1/outbox' => jsonResponse([]),
          '/api/v1/send' => jsonResponse({'ok': true, 'outbox_id': 'q1'}),
          _ => jsonResponse({'error': 'not found'}, 404),
        };
      },
      requests: requests,
      stored: const {
        'server_url': 'https://mail.example.com',
        'session_token': 't',
      },
      offline: MemoryOfflineStore(),
      sse: sse,
    );
    up = false;
    await tester.tap(find.text('Compose').first);
    await settle(tester);
    await tester.enterText(
      find.byKey(const Key('compose.to')),
      'luca@example.org,',
    );
    await settle(tester);
    await tester.enterText(
      find.byKey(const Key('compose.subject')),
      'On the train',
    );
    await tester.pump(const Duration(seconds: 3));
    await settle(tester);
    expect(find.text('Saved on this device'), findsOneWidget);
    final prefs = await SharedPreferences.getInstance();
    Iterable<String> kept() =>
        prefs.getKeys().where((k) => k.startsWith('offline_letter.'));
    expect(kept(), hasLength(1));

    await tester.tap(find.byKey(const Key('compose.send')));
    await settle(tester);
    expect(find.byKey(const Key('compose.send')), findsNothing);
    expect(
      textContaining('Will be sent when the server is back'),
      findsWidgets,
    );
    expect(kept(), hasLength(1));

    // Undo opens it again, with what was typed.
    await tester.tap(find.byKey(const Key('sent.undo')));
    await settle(tester);
    expect(find.text('On the train'), findsWidgets);
    await tester.tap(find.byKey(const Key('compose.send')));
    await settle(tester);

    up = true;
    requests.clear();
    sse.controllers.last.add(const SseOpen());
    await settle(tester);
    final sent = requests.singleWhere((r) => r.url.path == '/api/v1/send');
    final body = jsonDecode(sent.body) as Map;
    expect(body['subject'], 'On the train');
    expect(body['to'], ['luca@example.org']);
    expect(body['client_id'], isNotEmpty);
    expect(kept(), isEmpty);
    await tester.pump(const Duration(seconds: 12));
    await settle(tester);
  });
}
