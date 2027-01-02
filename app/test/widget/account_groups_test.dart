import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/accounts/accounts_screen.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  final stored = {
    'server_url': 'https://mail.example.com',
    'session_token': 'tok',
  };
  const second = '01a28a65-45b3-7668-96f1-1906008fe8c2';
  late List<Map<String, dynamic>> groups;
  late List<http.Request> requests;
  var aliases = const <String>[];
  var inRule = false;

  http.Response route(http.Request req) {
    final p = req.url.path;
    if (p == '/api/v1/account-groups' && req.method == 'POST') {
      final b = jsonDecode(req.body) as Map<String, dynamic>;
      if (groups.any((g) => g['name'] == b['name'])) {
        return jsonResponse({'error': 'group_name_taken'}, 409);
      }
      final g = {
        'id': 'g${groups.length + 1}',
        'name': b['name'],
        'account_ids': b['account_ids'],
        'addresses': b['addresses'],
      };
      groups.add(g);
      return jsonResponse(g);
    }
    if (p.startsWith('/api/v1/account-groups/') && req.method == 'DELETE') {
      if (inRule) return jsonResponse({'error': 'used_in_rule'}, 409);
      groups.removeWhere((g) => g['id'] == p.split('/').last);
      return jsonResponse({'ok': true});
    }
    return switch (p) {
      '/api/v1/setup' => jsonResponse({'needs_setup': false}),
      '/api/v1/auth/me' => jsonResponse(meJson()),
      '/api/v1/accounts' => jsonResponse([
        {...accountJson(), 'aliases': aliases},
        {
          ...accountJson(),
          'id': second,
          'email': 'me@home.example',
          'display_name': 'Home',
        },
      ]),
      '/api/v1/account-groups' => jsonResponse(groups),
      '/api/v1/threads' => jsonResponse(
        req.url.queryParameters['group'] == 'g1'
            ? [threadJson('t1', 'Grouped mail')]
            : [threadJson('t0', 'Hello')],
      ),
      _ => jsonResponse({'error': 'not found'}, 404),
    };
  }

  setUp(() {
    groups = [];
    requests = [];
    aliases = const [];
  });

  testWidgets('a group made from the account switcher becomes the scope', (
    tester,
  ) async {
    await pumpApp(tester, stored: stored, handler: route, requests: requests);
    await tester.tap(find.byKey(const Key('scope.button')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('scope.newGroup')));
    await settle(tester);

    // Needs a name and at least one account.
    final save = find.byKey(const Key('group.save'));
    expect(tester.widget<FilledButton>(save).onPressed, isNull);
    await tester.enterText(find.byKey(const Key('group.name')), 'Both');
    await tester.tap(find.byKey(const Key('group.account.$second')));
    await tester.tap(find.byKey(const Key('group.account.$accountId')));
    await tester.pump();
    await tester.tap(save);
    await settle(tester);

    // Accounts keep the drawer's order, whatever order they were ticked in.
    final post = requests.lastWhere(
      (r) => r.method == 'POST' && r.url.path == '/api/v1/account-groups',
    );
    expect(jsonDecode(post.body), {
      'name': 'Both',
      'account_ids': [accountId, second],
      'addresses': <Object>[],
    });

    // The new group is picked: the switcher closes and lists its inbox.
    expect(find.byKey(const Key('scope.group:g1')), findsNothing);
    expect(find.text('Grouped mail'), findsOneWidget);
    expect(find.text('Hello'), findsNothing);
    expect(requests.any((r) => r.url.queryParameters['group'] == 'g1'), isTrue);
  });

  testWidgets('groups are listed, refused on name clash, and deleted', (
    tester,
  ) async {
    groups = [
      {
        'id': 'g1',
        'name': 'Work',
        'account_ids': [accountId, second],
      },
    ];
    await pumpApp(tester, stored: stored, handler: route);
    final nav = tester.state<NavigatorState>(find.byType(Navigator).first);
    nav.push(MaterialPageRoute<void>(builder: (_) => const AccountsScreen()));
    await settle(tester);
    expect(find.byKey(const Key('group.g1')), findsOneWidget);
    expect(find.text('Work, Home'), findsOneWidget);

    await tester.tap(find.byKey(const Key('groups.new')));
    await settle(tester);
    await tester.enterText(find.byKey(const Key('group.name')), 'Work');
    await tester.tap(find.byKey(const Key('group.account.$second')));
    await tester.pump();
    await tester.tap(find.byKey(const Key('group.save')));
    await settle(tester);
    expect(
      find.text('You already have a group with this name'),
      findsOneWidget,
    );
    await tester.tap(find.text('Cancel'));
    await settle(tester);

    // A rule looks for it: refused, with the reason.
    inRule = true;
    await tester.tap(find.byKey(const Key('group.delete.g1')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('group.confirmDelete')));
    await settle(tester);
    expect(find.textContaining('A rule looks for it'), findsOneWidget);
    expect(groups, isNotEmpty);
    inRule = false;
    await tester.tap(find.byKey(const Key('group.delete.g1')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('group.confirmDelete')));
    await settle(tester);
    expect(find.byKey(const Key('group.g1')), findsNothing);
    expect(groups, isEmpty);
  });

  testWidgets('a group can hold single addresses of an account', (
    tester,
  ) async {
    aliases = ['club@example.com', 'shop@example.com'];
    await pumpApp(tester, stored: stored, handler: route, requests: requests);
    final nav = tester.state<NavigatorState>(find.byType(Navigator).first);
    nav.push(MaterialPageRoute<void>(builder: (_) => const AccountsScreen()));
    await settle(tester);
    await tester.tap(find.byKey(const Key('groups.new')));
    await settle(tester);
    await tester.enterText(find.byKey(const Key('group.name')), 'Shops');

    final whole = find.byKey(const Key('group.account.$accountId'));
    final shop = find.byKey(const Key('group.address.shop@example.com'));
    final club = find.byKey(const Key('group.address.club@example.com'));
    bool? ticked(Finder f) => tester.widget<CheckboxListTile>(f).value;
    Future<void> tap(Finder f) async {
      await tester.ensureVisible(f);
      await tester.tap(f);
      await tester.pump();
    }

    // The account takes all of its addresses along; without one of them, the
    // others stay.
    await tap(whole);
    expect([ticked(whole), ticked(shop), ticked(club)], [true, true, true]);
    await tap(club);
    expect([ticked(whole), ticked(shop), ticked(club)], [null, true, false]);
    expect(find.textContaining('mailing lists'), findsOneWidget);
    // All of them again: the account.
    await tap(club);
    expect(ticked(whole), isTrue);
    await tap(whole);
    expect([ticked(whole), ticked(shop)], [false, false]);
    await tap(shop);
    await tap(find.byKey(const Key('group.save')));
    await settle(tester);

    final post = requests.lastWhere(
      (r) => r.method == 'POST' && r.url.path == '/api/v1/account-groups',
    );
    expect(jsonDecode(post.body), {
      'name': 'Shops',
      'account_ids': <Object>[],
      'addresses': [
        {'account_id': accountId, 'address': 'shop@example.com'},
      ],
    });
    expect(find.text('shop@example.com'), findsOneWidget);
  });
}
