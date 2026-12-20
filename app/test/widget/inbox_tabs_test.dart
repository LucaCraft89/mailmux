import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<Uri> threadCalls;
  late bool tabsOn;
  setUp(() {
    threadCalls = [];
    tabsOn = true;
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
          },
        });
      case '/api/v1/unread':
        return jsonResponse({
          'total': 4,
          'accounts': {accountId: 4},
          'groups': {},
          'categories': {'primary': 1, 'promotions': 3},
        });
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

  testWidgets('with tabs off the inbox is one list', (tester) async {
    tabsOn = false;
    await open(tester);
    expect(find.byKey(const Key('inbox.tabs')), findsNothing);
    expect(threadCalls.last.queryParameters.containsKey('category'), isFalse);
    expect(find.text('In everything'), findsOneWidget);
  });
}
