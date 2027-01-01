import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/mail/thread_list.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

Map<String, dynamic> messageJson(String id) => {
  'id': id,
  'thread_id': 't0',
  'account_id': accountId,
  'subject': 'Hi',
  'from_name': 'A',
  'from_addr': 'a@example.com',
  'to': <Object>[],
  'date': '2026-12-18T09:00:00Z',
  'snippet': 'x',
  'is_seen': true,
  'is_flagged': false,
  'is_draft': false,
};

void main() {
  late List<String> threads;
  late List<String> messages;
  late List<(String, Map<String, dynamic>)> posts;
  const undo = {
    'unset': [
      {
        'together': ['a', 'b'],
      },
    ],
    'set': <Object>[],
  };
  setUp(() {
    threads = ['t0', 't1'];
    messages = ['m0', 'm1'];
    posts = [];
  });

  http.Response route(http.Request req) {
    final path = req.url.path.replaceFirst('/api/v1', '');
    if (req.method == 'POST' && path.startsWith('/threads/')) {
      posts.add((path, jsonDecode(req.body) as Map<String, dynamic>));
      switch (path) {
        case '/threads/merge':
          threads = ['t0'];
          return jsonResponse({'thread_id': 't0', 'undo': undo});
        case '/threads/split':
          messages = ['m0'];
          return jsonResponse({'thread_id': 't9', 'undo': undo});
        case '/threads/arrange':
          threads = ['t0', 't1'];
          messages = ['m0', 'm1'];
          return jsonResponse({'thread_id': null, 'undo': undo});
      }
    }
    return switch (path) {
      '/setup' => jsonResponse({'needs_setup': false}),
      '/auth/me' => jsonResponse(meJson()),
      '/accounts' => jsonResponse([accountJson()]),
      '/mailboxes' => jsonResponse(<Object>[]),
      '/threads' => jsonResponse([
        for (final id in threads) threadJson(id, 'Subject $id'),
      ]),
      '/threads/t0' => jsonResponse([
        for (final id in messages) messageJson(id),
      ]),
      '/messages/m0' || '/messages/m1' => jsonResponse({
        ...messageJson(path.split('/').last),
        'text': 'Words',
        'attachments': <Object>[],
      }),
      _ => jsonResponse({'error': 'not found'}, 404),
    };
  }

  testWidgets('ticked conversations merge into one, with Undo', (tester) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
    );
    await tester.tap(find.byKey(const Key('select.t0')));
    await settle(tester, 4);
    await tester.tap(find.byKey(const Key('bulk.more')));
    await settle(tester, 4);
    expect(find.byKey(const Key('bulk.selectAll')), findsOneWidget);
    expect(find.byKey(const Key('bulk.merge')), findsNothing);
    await tester.tap(find.byKey(const Key('bulk.more')));
    await settle(tester, 4);
    await tester.tap(find.byKey(const Key('select.t1')));
    await settle(tester, 4);
    await tester.tap(find.byKey(const Key('bulk.more')));
    await settle(tester, 4);
    await tester.tap(find.byKey(const Key('bulk.merge')));
    await settle(tester);
    expect(posts.single.$1, '/threads/merge');
    expect(posts.single.$2, {
      'thread_ids': ['t0', 't1'],
    });
    expect(find.byType(ThreadTile), findsOneWidget);
    expect(find.byKey(const Key('bulkBar')), findsNothing);

    await tester.tap(find.text('Undo'));
    await settle(tester);
    expect(posts.last.$1, '/threads/arrange');
    expect(posts.last.$2, undo);
    expect(find.byType(ThreadTile), findsNWidgets(2));
  });

  testWidgets('a reply splits off, the first message does not', (tester) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
    );
    await tester.tap(find.text('Subject t0'));
    await settle(tester);
    await tester.ensureVisible(find.byKey(const Key('messageMore.m1')));
    await settle(tester, 4);
    await tester.tap(find.byKey(const Key('messageMore.m1')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('split.m1')));
    await settle(tester);
    expect(posts.single.$1, '/threads/split');
    expect(posts.single.$2, {'message_id': 'm1'});
    expect(find.byKey(const Key('messageMore.m1')), findsNothing);

    // It was folded.
    if (find.byKey(const Key('messageMore.m0')).evaluate().isEmpty) {
      await tester.tap(find.byKey(const ValueKey('m0')));
      await settle(tester);
    }
    await tester.ensureVisible(find.byKey(const Key('messageMore.m0')));
    await settle(tester, 4);
    await tester.tap(find.byKey(const Key('messageMore.m0')));
    await settle(tester);
    expect(find.byKey(const Key('forwardAttachment.m0')), findsOneWidget);
    expect(find.byKey(const Key('split.m0')), findsNothing);
    expect(find.byKey(const Key('saveOriginal.m0')), findsOneWidget);
    // Android prints, like the web app.
    expect(find.byKey(const Key('print.m0')), findsOneWidget);
  });
}
