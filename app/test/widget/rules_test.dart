import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/settings/rules_screen.dart';
import 'package:mailmux/features/shell/home_shell.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<Map<String, dynamic>> rules;
  late List<http.Request> writes;
  setUp(() {
    rules = [
      {
        'id': 'r1',
        'name': 'Shop',
        'enabled': true,
        'query': 'from:shop.com',
        'account_id': null,
        'actions': [
          {'type': 'label', 'mailbox_id': 'mb-work'},
          {'type': 'archive'},
        ],
        'hits': 3,
        'last_hit_at': null,
      },
    ];
    writes = [];
  });

  http.Response route(http.Request req) {
    final p = req.url.path;
    if (req.method != 'GET') writes.add(req);
    if (p.startsWith('/api/v1/rules/') && req.method == 'PUT') {
      final body = jsonDecode(req.body) as Map<String, dynamic>;
      final id = p.split('/').last;
      final r = rules.firstWhere((r) => r['id'] == id);
      r.addAll(body);
      return jsonResponse(r);
    }
    if (p.startsWith('/api/v1/rules/') && req.method == 'DELETE') {
      rules.removeWhere((r) => r['id'] == p.split('/').last);
      return jsonResponse({'ok': true});
    }
    switch (p) {
      case '/api/v1/setup':
        return jsonResponse({'needs_setup': false});
      case '/api/v1/auth/me':
        return jsonResponse(meJson());
      case '/api/v1/accounts':
        return jsonResponse([accountJson()]);
      case '/api/v1/threads':
        return jsonResponse([]);
      case '/api/v1/mailboxes':
        return jsonResponse([
          {
            'id': 'mb-work',
            'account_id': accountId,
            'remote_id': 'Work',
            'name': 'Work',
            'role': 'custom',
            'selectable': true,
          },
        ]);
      case '/api/v1/search':
        return jsonResponse({
          'threads': [threadJson('t1', 'Your invoice')],
          'highlight': [],
        });
      case '/api/v1/rules':
        if (req.method == 'POST') {
          final body = jsonDecode(req.body) as Map<String, dynamic>;
          final r = {...body, 'id': 'r2', 'hits': 0, 'last_hit_at': null};
          rules.add(r);
          return jsonResponse(r);
        }
        return jsonResponse(rules);
    }
    return jsonResponse({'error': 'not found'}, 404);
  }

  Future<void> openRules(WidgetTester tester) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
    );
    Navigator.of(tester.element(find.byType(HomeShell)))
        .push(MaterialPageRoute<void>(builder: (_) => const RulesScreen()));
    await settle(tester);
  }

  testWidgets('lists rules with what they do; toggling saves', (tester) async {
    await openRules(tester);
    expect(find.text('Shop'), findsOneWidget);
    expect(textContaining('Label: Work · Skip the inbox'), findsWidgets);
    expect(textContaining('Used 3 times'), findsWidgets);

    await tester.tap(find.byKey(const Key('rule.r1.enabled')));
    await settle(tester);
    final put = writes.single;
    expect(put.method, 'PUT');
    expect(jsonDecode(put.body)['enabled'], false);
  });

  testWidgets('a new rule previews matches and saves its actions', (
    tester,
  ) async {
    await openRules(tester);
    await tester.tap(find.byKey(const Key('rules.add')));
    await settle(tester);
    await tester.enterText(
      find.byKey(const Key('rule.query')),
      'subject:invoice',
    );
    await tester.pump(const Duration(milliseconds: 500));
    await settle(tester);
    expect(find.byKey(const Key('rule.preview')), findsOneWidget);
    expect(textContaining('Your invoice'), findsWidgets);

    // No action yet: saving says so.
    await tester.tap(find.byKey(const Key('rule.save')));
    await settle(tester);
    expect(find.byKey(const Key('rule.error')), findsOneWidget);

    await tester.tap(find.byKey(const Key('rule.action.mark_read')));
    await tester.tap(find.byKey(const Key('rule.action.star')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('rule.save')));
    await settle(tester);

    final post = writes.singleWhere((r) => r.method == 'POST');
    expect(jsonDecode(post.body), {
      'name': 'subject:invoice',
      'enabled': true,
      'query': 'subject:invoice',
      'account_id': null,
      'actions': [
        {'type': 'mark_read'},
        {'type': 'star'},
      ],
    });
    expect(find.byType(RuleEditor), findsNothing);
    expect(find.text('subject:invoice'), findsWidgets);
  });

  testWidgets('delete asks first', (tester) async {
    await openRules(tester);
    await tester.tap(find.byKey(const Key('rule.r1.menu')));
    await settle(tester);
    await tester.tap(find.text('Delete'));
    await settle(tester);
    await tester.tap(find.byKey(const Key('rule.delete.confirm')));
    await settle(tester);
    expect(writes.single.method, 'DELETE');
    expect(find.text('Shop'), findsNothing);
  });
}
