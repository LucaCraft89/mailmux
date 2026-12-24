import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/mail/thread_list.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late Set<String> inbox, muted;
  late List<(String, Map<String, dynamic>)> posts;
  setUp(() {
    inbox = {'t0', 't1'};
    muted = {'t0'};
    posts = [];
  });

  http.Response route(http.Request req) {
    final path = req.url.path.replaceFirst('/api/v1', '');
    if (req.method == 'POST' && path.startsWith('/threads/')) {
      final body = jsonDecode(req.body) as Map<String, dynamic>;
      posts.add((path, body));
      final ids = (body['thread_ids'] as List).cast<String>();
      if (path == '/threads/actions') {
        inbox.addAll(ids);
        return jsonResponse({'changed': ids.length, 'skipped': <Object>[]});
      }
      final archived = [
        if (body['muted'] == true)
          for (final id in ids)
            if (inbox.remove(id)) id,
      ];
      body['muted'] == true ? muted.addAll(ids) : muted.removeAll(ids);
      return jsonResponse({'changed': ids.length, 'archived': archived});
    }
    return switch (path) {
      '/setup' => jsonResponse({'needs_setup': false}),
      '/auth/me' => jsonResponse(meJson()),
      '/accounts' => jsonResponse([accountJson()]),
      '/mailboxes' => jsonResponse(<Object>[]),
      '/threads' => jsonResponse([
        for (final id in ['t0', 't1'])
          if (inbox.contains(id))
            {...threadJson(id, 'Subject $id'), 'muted': muted.contains(id)},
      ]),
      _ => jsonResponse({'error': 'not found'}, 404),
    };
  }

  testWidgets('m mutes, Undo brings it back, m again unmutes', (tester) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
    );
    expect(find.byKey(const Key('thread.muted.t0')), findsOneWidget);
    expect(find.byKey(const Key('thread.muted.t1')), findsNothing);

    await tester.tap(find.byKey(const Key('select.t1')));
    await settle(tester, 4);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyM);
    await settle(tester);
    expect(posts.single.$1, '/threads/mute');
    expect(posts.single.$2, {
      'thread_ids': ['t1'],
      'muted': true,
    });
    expect(find.byType(ThreadTile), findsOneWidget);

    await tester.tap(find.text('Undo'));
    await settle(tester);
    expect(posts[1].$2['muted'], false);
    expect(posts[2].$1, '/threads/actions');
    expect(posts[2].$2, {
      'thread_ids': ['t1'],
      'op': 'inbox',
    });
    expect(find.byType(ThreadTile), findsNWidgets(2));

    // One that is muted already: unmuting leaves it where it is.
    await tester.tap(find.byKey(const Key('select.t0')));
    await settle(tester, 4);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyM);
    await settle(tester);
    expect(posts.last.$2, {
      'thread_ids': ['t0'],
      'muted': false,
    });
    expect(find.byKey(const Key('thread.muted.t0')), findsNothing);
    expect(find.byType(ThreadTile), findsNWidgets(2));
  });
}
