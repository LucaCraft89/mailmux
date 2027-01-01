import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/mail/tab_swipe.dart';
import 'package:mailmux/features/mail/thread_list.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<Uri> threadCalls;
  late bool tabsOn;
  late List<Map<String, dynamic>> tabs;
  late List<Object?> moves;
  late Map<String, String> swipes;
  setUp(() {
    threadCalls = [];
    tabsOn = true;
    tabs = [];
    moves = [];
    swipes = {};
  });

  http.Response route(http.Request req) {
    switch (req.url.path) {
      case '/api/v1/setup':
        return jsonResponse({'needs_setup': false});
      case '/api/v1/auth/me':
        return jsonResponse(meJson());
      case '/api/v1/accounts':
        return jsonResponse([accountJson()]);
      case '/api/v1/mailboxes':
        return jsonResponse([]);
      case '/api/v1/prefs':
        return jsonResponse({
          'revision': 1,
          'doc': {
            'inbox': {'tabs': tabsOn},
            'actions': swipes,
          },
        });
      case '/api/v1/unread':
        return jsonResponse({
          'total': 4,
          'accounts': {accountId: 4},
          'groups': {},
          'categories': {'primary': 1, 'promotions': 3},
        });
      case '/api/v1/tabs':
        if (req.method == 'POST') {
          tabs.add({'id': 'own-1', 'name': jsonDecode(req.body)['name']});
          return jsonResponse(tabs.last);
        }
        return jsonResponse({'tabs': tabs, 'senders': []});
      case '/api/v1/tabs/own-1':
        tabs.clear();
        return jsonResponse({'ok': true});
      case '/api/v1/threads/tab':
        moves.add(jsonDecode(req.body));
        return jsonResponse({'senders': []});
      case '/api/v1/threads':
        threadCalls.add(req.url);
        final c = req.url.queryParameters['category'];
        return jsonResponse([
          threadJson('t-${c ?? 'all'}', 'In ${c ?? 'everything'}'),
        ]);
    }
    return jsonResponse({'error': 'not found'}, 404);
  }

  Future<void> open(WidgetTester tester) => pumpApp(
    tester,
    stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
    handler: route,
  ).then((_) => settle(tester));

  test('where a swipe leads', () {
    const tabs = ['a', 'b', 'c'];
    const both = (right: true, left: true), one = (right: true, left: false);
    expect(swipedTab(tabs, 'a', both, right: false), 'b');
    expect(swipedTab(tabs, 'b', both, right: true), 'a');
    expect(swipedTab(tabs, 'a', both, right: true), isNull);
    expect(swipedTab(tabs, 'c', both, right: false), isNull);
    // Only one is free: round and round.
    expect(swipedTab(tabs, 'a', one, right: true), 'b');
    expect(swipedTab(tabs, 'c', one, right: true), 'a');
    expect(swipedTab(tabs, 'b', one, right: false), isNull);
  });

  String shown() =>
      threadCalls.last.queryParameters['category'] ?? 'everything';

  testWidgets('a swipe set to nothing changes the tab, the other one acts', (
    tester,
  ) async {
    swipes = {'swipe_start': 'none', 'swipe_end': 'toggle_read'};
    await open(tester);
    await tester.drag(find.text('In primary'), const Offset(200, 0));
    await settle(tester);
    expect(shown(), 'promotions');
    expect(find.text('In promotions'), findsOneWidget);
    // Too short.
    await tester.drag(find.text('In promotions'), const Offset(50, 0));
    await settle(tester);
    expect(shown(), 'promotions');
    // The row's own action, which the server of this test does not know.
    final calls = threadCalls.length;
    await tester.drag(find.text('In promotions'), const Offset(-1000, 0));
    await settle(tester);
    expect(find.text('In promotions'), findsOneWidget);
    expect(
      threadCalls.skip(calls).map((u) => u.queryParameters['category']),
      everyElement('promotions'),
    );
    await tester.pump(const Duration(seconds: 10));
  });

  testWidgets(
    'with both set to nothing they go both ways, also below the rows',
    (tester) async {
      swipes = {'swipe_start': 'none', 'swipe_end': 'none'};
      await open(tester);
      final list = find.byType(ThreadList);
      await tester.drag(list, const Offset(-200, 0));
      await settle(tester);
      expect(shown(), 'promotions');
      await tester.drag(find.text('In promotions'), const Offset(-200, 0));
      await settle(tester);
      expect(shown(), 'social');
      await tester.drag(list, const Offset(200, 0));
      await settle(tester);
      // It was loaded before.
      expect(find.text('In promotions'), findsOneWidget);
      expect(find.text('In social'), findsNothing);
    },
  );

  testWidgets('swipes with actions leave the tab alone', (tester) async {
    swipes = {'swipe_start': 'toggle_read', 'swipe_end': 'star'};
    await open(tester);
    await tester.drag(find.byType(ThreadList), const Offset(300, 0));
    await tester.drag(find.text('In primary'), const Offset(300, 0));
    await settle(tester);
    expect(shown(), 'primary');
    await tester.pump(const Duration(seconds: 10));
  });

  testWidgets('the inbox opens on Primary; tabs switch and show counts', (
    tester,
  ) async {
    await open(tester);
    expect(find.byKey(const Key('inbox.tabs')), findsOneWidget);
    expect(threadCalls.last.queryParameters['category'], 'primary');
    expect(find.text('In primary'), findsOneWidget);
    // Unread conversations show on the other tabs.
    expect(
      find.descendant(
        of: find.byKey(const Key('inbox.tab.promotions')),
        matching: find.text('3'),
      ),
      findsOneWidget,
    );

    await tester.tap(find.byKey(const Key('inbox.tab.promotions')));
    await settle(tester);
    expect(threadCalls.last.queryParameters['category'], 'promotions');
    expect(find.text('In promotions'), findsOneWidget);

    await tester.tap(find.byKey(const Key('inbox.tab.primary')));
    await settle(tester);
    expect(find.text('In primary'), findsOneWidget);
  });

  testWidgets('a conversation moves to a new tab with its sender', (
    tester,
  ) async {
    await open(tester);
    await tester.longPress(find.text('In primary'));
    await settle(tester);
    await tester.tap(find.byKey(const Key('bulk.more')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('bulk.tab')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('tab.senders')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('tab.pick.new')));
    await settle(tester);
    await tester.enterText(find.byKey(const Key('tab.name')), 'Family');
    await tester.tap(find.byKey(const Key('tab.name.ok')));
    await settle(tester);
    expect(moves, [
      {
        'thread_ids': ['t-primary'],
        'tab': 'own-1',
        'senders': true,
      },
    ]);
    expect(find.text('Moved to Family'), findsWidgets);
    await tester.tap(find.byKey(const Key('inbox.tab.own-1')));
    await settle(tester);
    expect(threadCalls.last.queryParameters['category'], 'own-1');
    expect(find.text('In own-1'), findsOneWidget);
  });

  testWidgets('with tabs off the inbox is one list', (tester) async {
    tabsOn = false;
    await open(tester);
    expect(find.byKey(const Key('inbox.tabs')), findsNothing);
    expect(threadCalls.last.queryParameters.containsKey('category'), isFalse);
    expect(find.text('In everything'), findsOneWidget);
  });
}
