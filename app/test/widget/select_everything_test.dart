import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/mail/thread_list.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  const total = 1200;
  late List<String> all;
  late List<(String, Map<String, dynamic>)> calls;
  late int busy;

  setUp(() {
    all = [for (var i = 0; i < total; i++) 't$i'];
    calls = [];
    busy = 1;
  });

  http.Response route(http.Request req) {
    final p = req.url.path.replaceFirst('/api/v1', '');
    final body = req.method == 'POST' && req.body.isNotEmpty
        ? jsonDecode(req.body) as Map<String, dynamic>
        : <String, dynamic>{};
    List<String> ids() => (body['thread_ids'] as List).cast<String>();
    switch (p) {
      case '/setup':
        return jsonResponse({'needs_setup': false});
      case '/auth/me':
        return jsonResponse(meJson());
      case '/accounts':
        return jsonResponse([accountJson()]);
      case '/mailboxes':
        return jsonResponse([]);
      case '/threads':
        final q = req.url.queryParameters;
        final from = q['before_id'] == null ? 0 : all.indexOf(q['before_id']!);
        return jsonResponse([
          for (final id
              in all
                  .skip(q['before_id'] == null ? 0 : from + 1)
                  .take(int.parse(q['limit']!)))
            threadJson(id, 'Subject $id', unread: 1),
        ]);
      case '/threads/ids':
        calls.add((p, req.url.queryParameters));
        return jsonResponse({
          'ids': all,
          'more': false,
          'account_ids': [accountId],
        });
      case '/threads/flags':
        calls.add((p, body));
        return jsonResponse({'changed': 2, 'threads': ids().take(2).toList()});
      case '/threads/actions':
        calls.add((p, body));
        all.removeWhere(ids().toSet().contains);
        return jsonResponse({
          'changed': ids().length,
          'skipped': [],
          'undo': [
            for (final t in ids()) ['m$t', accountId, 'mb-in'],
          ],
        });
      case '/threads/restore':
        calls.add((p, body));
        final moves = body['moves'] as List;
        return jsonResponse({
          'changed': 1,
          'left': busy-- > 0 ? moves.take(3).toList() : [],
        });
    }
    return jsonResponse({'error': 'not found'}, 404);
  }

  Future<void> open(WidgetTester tester) => pumpApp(
    tester,
    stored: {'server_url': 'https://mail.example.com', 'session_token': 'tok'},
    handler: route,
  );

  Future<void> selectShown(WidgetTester tester) async {
    await tester.tap(find.byKey(const Key('select.t1')));
    await settle(tester, 4);
    expect(find.byKey(const Key('bulk.everything')), findsNothing);
    await tester.tap(find.byKey(const Key('bulk.more')));
    await settle(tester, 4);
    await tester.tap(find.byKey(const Key('bulk.selectAll')));
    await settle(tester, 4);
  }

  testWidgets('everything in the list, loaded or not, can be deleted', (
    tester,
  ) async {
    await open(tester);
    await selectShown(tester);
    await tester.tap(find.byKey(const Key('bulk.everything')));
    await settle(tester, 4);
    expect(calls.single.$2['role'], 'inbox');
    expect(find.bySemanticsLabel('$total selected'), findsOneWidget);
    calls.clear();

    await tester.tap(find.byKey(const Key('bulk.trash')));
    await settle(tester);
    expect(calls, isEmpty);
    expect(textContaining('1,200 conversations'), findsWidgets);
    await tester.tap(find.byKey(const Key('many.confirm')));
    await settle(tester);
    expect(
      [for (final c in calls) (c.$2['thread_ids'] as List).length],
      [500, 500, 200],
    );
    expect(find.text('1200 conversations moved to Trash'), findsOneWidget);
    expect(find.byType(ThreadTile), findsNothing);
    calls.clear();

    // What the mail server is still moving is asked for again.
    await tester.tap(find.text('Undo'));
    await settle(tester);
    await tester.pump(const Duration(seconds: 2));
    await settle(tester);
    expect(
      [for (final c in calls) (c.$1, (c.$2['moves'] as List).length)],
      [('/threads/restore', 1200), ('/threads/restore', 3)],
    );
    expect(find.text('Undone'), findsOneWidget);
  });

  testWidgets('several are marked read at once, and Undo knows which', (
    tester,
  ) async {
    await open(tester);
    for (final id in ['t0', 't1', 't2']) {
      await tester.tap(find.byKey(Key('select.$id')));
      await settle(tester, 2);
    }
    // The fakes come unread.
    await tester.tap(find.byKey(const Key('bulk.read')));
    await settle(tester);
    expect(calls.single.$2, {
      'thread_ids': ['t0', 't1', 't2'],
      'seen': true,
    });
    expect(find.text('2 conversations marked as read'), findsOneWidget);
    await tester.tap(find.text('Undo'));
    await settle(tester);
    expect(calls.last.$2, {
      'thread_ids': ['t0', 't1'],
      'seen': false,
    });
  });

  testWidgets('on a phone the actions that do not fit are in the menu', (
    tester,
  ) async {
    await pumpApp(
      tester,
      stored: {
        'server_url': 'https://mail.example.com',
        'session_token': 'tok',
      },
      handler: route,
      size: const Size(360, 740),
    );
    await tester.tap(find.byKey(const Key('select.t1')));
    await settle(tester, 4);
    for (final k in ['archive', 'trash', 'read']) {
      expect(find.byKey(Key('bulk.$k')), findsOneWidget);
    }
    expect(find.byKey(const Key('bulk.move')), findsNothing);
    await tester.tap(find.byKey(const Key('bulk.more')));
    await settle(tester, 4);
    expect(find.byKey(const Key('bulk.move')), findsOneWidget);
    await tester.tap(find.byKey(const Key('bulk.star')));
    await settle(tester);
    expect(calls.single.$2['flagged'], true);
  });
}
