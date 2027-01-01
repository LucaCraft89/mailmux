import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../helpers/fakes.dart';

void main() {
  final stored = {
    'server_url': 'https://mail.example.com',
    'session_token': 'tok',
  };
  const second = '01a28a65-45b3-7668-96f1-1906008fe8c2';
  late List<http.Request> requests;

  http.Response route(http.Request req) {
    final q = req.url.queryParameters;
    return switch (req.url.path) {
      '/api/v1/setup' => jsonResponse({'needs_setup': false}),
      '/api/v1/auth/me' => jsonResponse(meJson()),
      '/api/v1/accounts' => jsonResponse([
        accountJson(),
        {
          ...accountJson(),
          'id': second,
          'email': 'me@home.example',
          'display_name': 'Home',
        },
      ]),
      '/api/v1/account-groups' => jsonResponse([
        {
          'id': 'g1',
          'name': 'Both',
          'account_ids': [accountId, second],
        },
      ]),
      '/api/v1/mailboxes' => jsonResponse([
        {
          'id': 'mb-work',
          'account_id': accountId,
          'name': 'WorkLabel',
          'role': 'custom',
          'selectable': true,
        },
        {
          'id': 'mb-home',
          'account_id': second,
          'name': 'HomeLabel',
          'role': 'custom',
          'selectable': true,
        },
      ]),
      '/api/v1/unread' => jsonResponse({
        'total': 5,
        'accounts': {accountId: 2, second: 3},
        'groups': {'g1': 5},
      }),
      '/api/v1/threads' => jsonResponse([
        threadJson(
          't-${q['account'] ?? q['group'] ?? 'all'}',
          'List ${q['role']} ${q['account'] == second ? 'home' : q['account'] ?? q['group'] ?? 'all'}',
        ),
      ]),
      '/api/v1/search' => jsonResponse({
        'threads': [
          threadJson('s', 'Found ${q['account'] == second ? 'home' : 'all'}'),
        ],
        'highlight': <String>[],
        if (q['q'] == 'hel') 'begins': true,
      }),
      _ => jsonResponse({'error': 'not found'}, 404),
    };
  }

  setUp(() => requests = []);

  Future<void> pick(WidgetTester tester, String key) async {
    await tester.tap(find.byKey(const Key('scope.button')));
    await settle(tester);
    await tester.tap(find.byKey(Key('scope.$key')));
    await settle(tester);
  }

  testWidgets('picking an account scopes every folder, labels and search', (
    tester,
  ) async {
    await pumpApp(tester, stored: stored, handler: route, requests: requests);
    expect(find.text('List inbox all'), findsOneWidget);
    expect(find.text('WorkLabel'), findsOneWidget);
    expect(find.text('HomeLabel'), findsOneWidget);
    // Accounts and groups live in the switcher now, not the drawer.
    expect(find.byKey(const Key('drawer.newGroup')), findsNothing);

    await tester.tap(find.byKey(const Key('scope.button')));
    await settle(tester);
    // Unread counts per row.
    expect(find.text('5'), findsNWidgets(2)); // all, group
    expect(find.text('3'), findsOneWidget);
    await tester.tap(find.byKey(const Key('scope.account:$second')));
    await settle(tester);

    expect(find.text('List inbox home'), findsOneWidget);
    expect(find.byKey(const Key('list.title')), findsOneWidget);
    expect(find.text('HomeLabel'), findsOneWidget);
    expect(find.text('WorkLabel'), findsNothing);
    final prefs = await SharedPreferences.getInstance();
    expect(prefs.getString('account_scope'), 'account:$second');

    // Another folder keeps the account.
    await tester.tap(find.text('Sent'));
    await settle(tester);
    expect(find.text('List sent home'), findsOneWidget);

    // Search follows the account; the chip widens it.
    await tester.enterText(find.byKey(const Key('search.bar')), 'hello');
    await tester.testTextInput.receiveAction(TextInputAction.search);
    await settle(tester);
    expect(find.text('Found home'), findsOneWidget);
    expect(
      requests
          .lastWhere((r) => r.url.path == '/api/v1/search')
          .url
          .queryParameters['account'],
      second,
    );
    await tester.tap(find.byKey(const Key('search.everywhere')));
    await settle(tester);
    expect(find.text('Found all'), findsOneWidget);
    expect(find.byKey(const Key('search.everywhere')), findsNothing);

    // Found by the beginning of the word: it says so.
    expect(find.byKey(const Key('search.begins')), findsNothing);
    await tester.enterText(find.byKey(const Key('search.bar')), 'hel');
    await tester.testTextInput.receiveAction(TextInputAction.search);
    await settle(tester);
    expect(find.byKey(const Key('search.begins')), findsOneWidget);
  });

  testWidgets('switching accounts keeps the folder; the pick is remembered', (
    tester,
  ) async {
    await pumpApp(
      tester,
      stored: stored,
      handler: route,
      initialPrefs: {'account_scope': 'group:g1'},
    );
    expect(find.text('List inbox g1'), findsOneWidget);
    await tester.tap(find.text('Archive'));
    await settle(tester);
    expect(find.text('List archive g1'), findsOneWidget);

    await pick(tester, 'all');
    expect(find.text('List archive all'), findsOneWidget);
  });

  testWidgets('a swipe on the avatar steps through the accounts', (
    tester,
  ) async {
    await pumpApp(tester, stored: stored, handler: route);
    final button = find.byKey(const Key('scope.button'));
    await tester.fling(button, const Offset(0, 60), 800);
    await settle(tester);
    expect(find.text('List inbox $accountId'), findsOneWidget);
    await tester.fling(button, const Offset(0, -60), 800);
    await settle(tester);
    expect(find.text('List inbox all'), findsOneWidget);
    // Backwards from the start wraps to the last group.
    await tester.fling(button, const Offset(0, -60), 800);
    await settle(tester);
    expect(find.text('List inbox g1'), findsOneWidget);
  });

  testWidgets('a forgotten account falls back to all accounts', (tester) async {
    await pumpApp(
      tester,
      stored: stored,
      handler: route,
      initialPrefs: {'account_scope': 'account:gone'},
    );
    expect(find.text('List inbox all'), findsOneWidget);
  });
}
