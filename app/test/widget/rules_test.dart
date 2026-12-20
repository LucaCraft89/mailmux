import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/compose/body_editor.dart';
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
    if (p == '/api/v1/rules/order') {
      final ids = (jsonDecode(req.body)['ids'] as List).cast<String>();
      rules.sort(
        (a, b) => ids.indexOf(a['id']).compareTo(ids.indexOf(b['id'])),
      );
      return jsonResponse(rules);
    }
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
      case '/api/v1/rules/import':
        final body = jsonDecode(req.body) as Map<String, dynamic>;
        expect(body['format'], 'gmail');
        expect(body['xml'], contains('<feed'));
        return jsonResponse({
          'created': [
            {
              'id': 'r9',
              'name': 'Gmail: from:promo@shop.example',
              'enabled': true,
              'query': 'from:promo@shop.example',
              'account_id': body['account_id'],
              'actions': [
                {'type': 'archive'},
              ],
              'hits': 0,
              'last_hit_at': null,
            },
          ],
          'skipped': [
            {'query': 'from:', 'reason': 'query: it would match every message'},
          ],
          'notes': [
            {
              'rule_id': 'r9',
              'dropped': ['forward to a@b.c'],
            },
          ],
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

  Future<void> openRules(
    WidgetTester tester, {
    List<Override> overrides = const [],
  }) async {
    await pumpApp(
      tester,
      overrides: overrides,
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

  testWidgets('imports a Gmail filters file and says what was left out', (
    tester,
  ) async {
    await openRules(
      tester,
      overrides: [
        filePickerProvider.overrideWithValue(
          ({required images}) async => [
            PickedFile(
              'mailFilters.xml',
              Uint8List.fromList(utf8.encode('<feed><entry/></feed>')),
              'text/xml',
            ),
          ],
        ),
      ],
    );
    await tester.tap(find.byKey(const Key('rules.import')));
    await settle(tester);
    expect(textContaining('mailFilters.xml'), findsWidgets);
    await tester.tap(find.byKey(const Key('rules.import.pick')));
    await settle(tester);

    final post = writes.singleWhere((r) => r.url.path.endsWith('/import'));
    expect(jsonDecode(post.body)['account_id'], isNull);
    expect(find.byKey(const Key('rules.import.result')), findsOneWidget);
    expect(find.text('1 rule imported'), findsOneWidget);
    expect(textContaining('it would match every message'), findsWidgets);
    expect(find.text('forward to a@b.c'), findsOneWidget);
  });

  testWidgets('rules can be moved; the new order is saved', (tester) async {
    rules.add({
      'id': 'r2',
      'name': 'News',
      'enabled': true,
      'query': 'from:news.com',
      'account_id': null,
      'actions': [
        {'type': 'mark_read'},
      ],
      'hits': 0,
      'last_hit_at': null,
    });
    await openRules(tester);
    double y(String id) => tester.getTopLeft(find.byKey(Key('rule.$id'))).dy;
    expect(y('r1') < y('r2'), isTrue);

    await tester.tap(find.byKey(const Key('rule.r1.menu')));
    await settle(tester);
    expect(find.text('Move up'), findsNothing);
    await tester.tap(find.text('Move down'));
    await settle(tester);

    final put = writes.singleWhere((r) => r.url.path.endsWith('/order'));
    expect(jsonDecode(put.body), {
      'ids': ['r2', 'r1'],
    });
    expect(y('r2') < y('r1'), isTrue);

    // Dragging by the handle works too.
    await tester.drag(
      find.byKey(const Key('rule.r1.drag')),
      const Offset(0, -300),
    );
    await settle(tester);
    expect(jsonDecode(writes.last.body), {
      'ids': ['r1', 'r2'],
    });
    expect(y('r1') < y('r2'), isTrue);
  });
}
