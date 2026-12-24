import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/compose/compose_screen.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<(String, Map<String, dynamic>)> posts;
  late List<Object> events;

  Map<String, dynamic> mail(int n) => {
    'thread_id': 't$n',
    'subject': 'Subject $n',
    'from': 'From $n',
    'date': '2026-12-0${n}T10:00:00Z',
  };

  late bool own;
  setUp(() {
    own = true;
    posts = [];
    events = [
      {
        'used': {'tool': 'search', 'query': 'from:news'},
      },
      {
        'used': {'tool': 'read', 'mail': mail(1)},
      },
      {
        'proposal': {
          'kind': 'change',
          'action': 'archive',
          'label': null,
          'mail': [for (var i = 1; i < 8; i++) mail(i)],
        },
      },
      {'text': 'Seven are '},
      {'text': 'ready.'},
      {
        'history': [
          {'role': 'user', 'content': 'x'},
        ],
      },
      {'done': true},
    ];
  });

  http.Response route(http.Request req) {
    final p = req.url.path.replaceFirst('/api/v1', '');
    if (req.method == 'POST' && (p.startsWith('/ai/') || p.contains('act'))) {
      posts.add((p, jsonDecode(req.body) as Map<String, dynamic>));
    }
    return switch (p) {
      '/ai/chat' => http.Response.bytes(
        utf8.encode(
          [for (final e in events) 'data: ${jsonEncode(e)}\n\n'].join(),
        ),
        200,
      ),
      '/ai/chat/confirm' => jsonResponse({'changed': 7, 'skipped': 0}),
      '/threads/actions' => jsonResponse({'changed': 7, 'skipped': <Object>[]}),
      '/setup' => jsonResponse({'needs_setup': false}),
      '/auth/me' => jsonResponse(meJson()),
      '/accounts' => jsonResponse([accountJson()]),
      '/ai' => jsonResponse({
        'model': 'qwen',
        'host': own ? 'ollama' : 'other.example.com',
        'own': own,
      }),
      '/ai/digest' => jsonResponse({'making': false, 'seen': true}),
      '/prefs' => jsonResponse({'revision': 1, 'doc': <String, dynamic>{}}),
      _ => jsonResponse(<Object>[]),
    };
  }

  Future<void> written(WidgetTester tester) async {
    await settle(tester);
    await tester.runAsync(
      () => Future<void>.delayed(const Duration(milliseconds: 50)),
    );
    await settle(tester);
  }

  Future<void> start(WidgetTester tester) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
      size: const Size(1400, 900),
    );
    await settle(tester);
    final entry = find.byKey(const Key('drawer.chat'));
    await tester.ensureVisible(entry);
    await settle(tester);
    await tester.tap(entry);
    await settle(tester);
  }

  Future<void> say(WidgetTester tester, String s) async {
    await tester.enterText(find.byKey(const Key('chat.text')), s);
    await settle(tester);
    await tester.tap(find.byKey(const Key('chat.send')));
    await written(tester);
  }

  Finder text(String s) =>
      find.byWidgetPredicate((w) => w is SelectableText && w.data == s);

  testWidgets('changes happen only when confirmed, and can be undone', (
    tester,
  ) async {
    await start(tester);
    await say(tester, 'Archive the news');
    expect(posts.single.$2, {
      'message': 'Archive the news',
      'history': <Object>[],
      'host': 'ollama',
    });
    expect(text('Seven are ready.'), findsOneWidget);
    expect(find.text('Searched: from:news'), findsOneWidget);
    expect(find.text('Read: Subject 1 (From 1)'), findsOneWidget);
    expect(find.text('Archive 7 conversations?'), findsOneWidget);
    expect(find.text('Subject 6'), findsNothing);
    expect(find.text('2 more'), findsOneWidget);

    await tester.tap(find.byKey(const Key('chat.confirm')));
    await written(tester);
    expect(posts.last.$1, '/ai/chat/confirm');
    expect(posts.last.$2, {
      'action': 'archive',
      'label': '',
      'conversation_ids': [for (var i = 1; i < 8; i++) 't$i'],
    });
    expect(find.byKey(const Key('chat.confirm')), findsNothing);
    await tester.tap(find.byKey(const Key('chat.undo')));
    await written(tester);
    expect(posts.last.$2['action'], 'inbox');
    expect(find.text('Taken back'), findsOneWidget);

    // The next message carries what the server gave.
    events = [
      {'text': 'See https://bad.example'},
      {'done': true},
    ];
    await say(tester, 'Thanks');
    expect(posts.last.$2['history'], hasLength(1));
    expect(find.byKey(const Key('ai.risky')), findsOneWidget);

    await tester.tap(find.byKey(const Key('chat.new')));
    await settle(tester);
    expect(text('Thanks'), findsNothing);
  });

  testWidgets('trying again after the model changed asks first', (
    tester,
  ) async {
    events = [
      {'error': 'ai_changed'},
    ];
    await start(tester);
    own = false;
    await say(tester, 'Hello');
    final sent = posts.length;
    await tester.tap(find.text('Retry'));
    await settle(tester);
    expect(find.text('Send mail to other.example.com?'), findsOneWidget);
    expect(posts, hasLength(sent));
    events = [
      {'done': true},
    ];
    await tester.tap(find.byKey(const Key('ai.agree')));
    await written(tester);
    expect(posts.last.$2['host'], 'other.example.com');
  });

  testWidgets('a draft opens in the composer', (tester) async {
    events = [
      {
        'proposal': {
          'kind': 'draft',
          'account_id': 'a1',
          'to': ['anna@x.example'],
          'cc': <Object>[],
          'subject': 'Lunch',
          'text': 'Tuesday is fine.',
        },
      },
      {'text': 'Check it.'},
      {'done': true},
    ];
    await start(tester);
    await say(tester, 'Write to Anna');
    expect(find.text('To: anna@x.example'), findsOneWidget);
    await tester.tap(find.byKey(const Key('chat.openDraft')));
    await settle(tester);
    expect(find.byType(ComposeScreen), findsOneWidget);
    expect(find.text('Tuesday is fine.', findRichText: true), findsWidgets);
    expect(posts.map((p) => p.$1), ['/ai/chat']);
  });

  testWidgets('says why it failed and tries again', (tester) async {
    final good = events;
    events = [
      {'error': 'ai_no_tools'},
    ];
    await start(tester);
    await say(tester, 'Archive the news');
    expect(find.textContaining('supports tools'), findsOneWidget);
    events = good;
    await tester.tap(find.text('Retry'));
    await written(tester);
    expect(find.byKey(const Key('chat.error')), findsNothing);
    expect(text('Archive the news'), findsOneWidget);
    expect(text('Seven are ready.'), findsOneWidget);
  });
}
