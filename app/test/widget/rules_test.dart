import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/compose/body_editor.dart';
import 'package:mailmux/features/mail/sender_notices.dart';
import 'package:mailmux/features/settings/rules_screen.dart';
import 'package:mailmux/features/settings/settings_pages.dart';
import 'package:mailmux/features/shell/home_shell.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<Map<String, dynamic>> rules;
  late List<http.Request> writes;
  late List<Map<String, dynamic>> imports;
  late List<Map<String, String>> searches;
  Set<String>? quiet;
  Map<String, dynamic>? quietAccounts;
  setUp(() {
    quietAccounts = {'account_ids': <Object>[], 'addresses': <Object>[]};
    searches = [];
    quiet = {};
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
    imports = [];
  });

  http.Response route(http.Request req) {
    final p = req.url.path;
    if (req.method != 'GET') writes.add(req);
    if (p == '/api/v1/rules/order') {
      final ids = (jsonDecode(req.body)['ids'] as List).cast<String>();
      rules.sort(
        (a, b) => ids
            .indexOf(a['id'] as String)
            .compareTo(ids.indexOf(b['id'] as String)),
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
        return jsonResponse([
          {
            ...accountJson(),
            'aliases': ['shop@example.com'],
          },
        ]);
      case '/api/v1/tabs':
        return jsonResponse({
          'tabs': <Object>[],
          'senders': <Object>[],
          'quiet': ?quiet?.toList(),
        });
      case '/api/v1/tabs/quiet':
        final body = jsonDecode(req.body) as Map<String, dynamic>;
        final tab = body['tab'] as String;
        body['quiet'] == true ? quiet!.add(tab) : quiet!.remove(tab);
        return jsonResponse({'ok': true});
      case '/api/v1/push/accounts' when quietAccounts != null:
        if (req.method == 'PUT') {
          quietAccounts = jsonDecode(req.body) as Map<String, dynamic>;
        }
        return jsonResponse(quietAccounts!);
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
        searches.add(req.url.queryParameters);
        return jsonResponse({
          'threads': [threadJson('t1', 'Your invoice')],
          'highlight': [],
        });
      case '/api/v1/labels':
        return jsonResponse([
          {
            'id': 'lb-gh',
            'name': 'GitHub',
            'color': 'purple',
            'created_at': '2026-12-20T00:00:00Z',
          },
        ]);
      case '/api/v1/rules/import':
        final body = jsonDecode(req.body) as Map<String, dynamic>;
        imports.add(body);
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
      case '/api/v1/rules/webhook/test':
        final url = (jsonDecode(req.body) as Map)['url'] as String;
        return jsonResponse({'error': url.contains('bad') ? '404' : null});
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

  /// Picks [text] in a dropdown.
  Future<void> pick(WidgetTester tester, String key, String text) async {
    final box = find.byKey(Key(key));
    await tester.ensureVisible(box);
    await settle(tester);
    await tester.tap(box);
    await settle(tester);
    await tester.tap(find.text(text).last);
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
    await pick(tester, 'rule.field.0', 'Subject');
    await tester.enterText(find.byKey(const Key('rule.text.0')), 'invoice');
    await tester.pump(const Duration(milliseconds: 500));
    await settle(tester);
    expect(find.byKey(const Key('rule.preview')), findsOneWidget);
    expect(textContaining('Your invoice'), findsWidgets);

    // No action yet: saving says so.
    await tester.tap(find.byKey(const Key('rule.save')));
    await settle(tester);
    expect(find.byKey(const Key('rule.error')), findsOneWidget);

    final read = find.byKey(const Key('rule.action.mark_read'));
    final star = find.byKey(const Key('rule.action.star'));
    final list = find.byType(ListView).last;
    await tester.dragUntilVisible(read, list, const Offset(0, -100));
    await settle(tester);
    await tester.tap(read);
    await tester.dragUntilVisible(star, list, const Offset(0, -100));
    await settle(tester);
    await tester.tap(star);
    await settle(tester);
    // One replaces the other.
    await pick(tester, 'rule.notify', "Don't notify");
    await pick(tester, 'rule.notify', 'Always notify');
    await tester.tap(find.byKey(const Key('rule.save')));
    await settle(tester);

    final post = writes.singleWhere((r) => r.method == 'POST');
    expect(jsonDecode(post.body), {
      'name': 'Subject contains invoice',
      'enabled': true,
      'query': 'subject:invoice',
      'account_id': null,
      'address': null,
      'actions': [
        {'type': 'mark_read'},
        {'type': 'star'},
        {'type': 'notify'},
      ],
    });
    expect(find.byType(RuleEditor), findsNothing);
    expect(find.text('Subject contains invoice'), findsWidgets);
  });

  testWidgets('conditions, an address, and the search behind them', (
    tester,
  ) async {
    await openRules(tester);
    await tester.tap(find.byKey(const Key('rules.add')));
    await settle(tester);
    Finder k(String x) => find.byKey(Key(x));
    // Nothing said yet.
    await tester.tap(k('rule.save'));
    await settle(tester);
    expect(textContaining('Say which mail'), findsWidgets);

    await tester.enterText(k('rule.text.0'), 'aliexpress');
    await tester.tap(k('rule.condition.add'));
    await settle(tester);
    await pick(tester, 'rule.op.1', 'does not contain');
    await tester.enterText(k('rule.text.1'), 'order, on its way');
    await pick(tester, 'rule.account', 'shop@example.com');
    await pick(tester, 'rule.notify', "Don't notify");
    await tester.pump(const Duration(milliseconds: 500));
    await settle(tester);
    expect(searches.last['address'], 'shop@example.com');
    expect(
      searches.last['q'],
      'from:aliexpress -subject:(order OR "on its way")',
    );

    // As text, and back.
    await tester.drag(find.byType(ListView).last, const Offset(0, 1500));
    await settle(tester);
    await tester.tap(k('rule.advanced'));
    await settle(tester);
    expect(k('rule.text.0'), findsNothing);
    await tester.enterText(k('rule.query'), 'from:aliexpress is:unread');
    await settle(tester);
    expect(tester.widget<ButtonStyleButton>(k('rule.simple')).enabled, isFalse);
    await tester.enterText(
      k('rule.query'),
      'from:=a@x.example OR subject:sale OR has:attachment',
    );
    await settle(tester);
    await tester.tap(k('rule.simple'));
    await settle(tester);
    expect(find.text('is exactly'), findsOneWidget);
    expect(k('rule.text.2'), findsNothing);
    await tester.tap(k('rule.remove.2'));
    await settle(tester);
    await tester.tap(k('rule.save'));
    await settle(tester);
    final body = jsonDecode(writes.single.body) as Map;
    expect(body['query'], 'from:=a@x.example OR subject:sale');
    expect(body['account_id'], accountId);
    expect(body['address'], 'shop@example.com');
    expect(body['actions'], [
      {'type': 'silent'},
    ]);
    expect(textContaining('shop@example.com'), findsWidgets);
    expect(
      textContaining('From is exactly a@x.example or Subject contains sale'),
      findsWidgets,
    );
  });

  testWidgets('all mail of an address; a rule left alone keeps its search', (
    tester,
  ) async {
    rules.first['query'] = 'label:work OR (a b)';
    await openRules(tester);
    await tester.tap(find.text('Shop'));
    await settle(tester);
    expect(find.byKey(const Key('rule.query')), findsOneWidget);
    await pick(tester, 'rule.account', 'shop@example.com');
    await tester.tap(find.byKey(const Key('rule.save')));
    await settle(tester);
    expect(jsonDecode(writes.last.body)['query'], 'label:work OR (a b)');

    await tester.tap(find.byKey(const Key('rules.add')));
    await settle(tester);
    await pick(tester, 'rule.account', 'shop@example.com');
    await pick(tester, 'rule.notify', "Don't notify");
    await tester.tap(find.byKey(const Key('rule.save')));
    await settle(tester);
    final body = jsonDecode(writes.last.body) as Map;
    expect(body['query'], '');
    expect(body['name'], 'All new mail');
  });

  testWidgets('an older server gets nothing it does not know', (tester) async {
    quiet = null;
    await openRules(tester);
    await tester.tap(find.byKey(const Key('rules.add')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('rule.account')));
    await settle(tester);
    expect(find.text('shop@example.com'), findsNothing);
    await tester.tap(find.text('All accounts').last);
    await settle(tester);
    await tester.tap(find.byKey(const Key('rule.op.0')));
    await settle(tester);
    expect(find.text('is exactly'), findsNothing);
  });

  testWidgets('tabs that do not notify', (tester) async {
    await openRules(tester);
    Navigator.of(
      tester.element(find.byType(RulesScreen)),
    ).push(MaterialPageRoute<void>(builder: SettingsPage.notifications.open));
    await settle(tester);
    final row = find.byKey(const Key('notice.tab.promotions'));
    await tester.ensureVisible(row);
    await settle(tester);
    expect(tester.widget<SwitchListTile>(row).value, isTrue);
    await tester.tap(row);
    await settle(tester);
    expect(quiet, {'promotions'});
    expect(tester.widget<SwitchListTile>(row).value, isFalse);
    await tester.tap(row);
    await settle(tester);
    expect(quiet, isEmpty);
  });

  testWidgets('accounts and addresses that do not notify', (tester) async {
    await openRules(tester);
    Navigator.of(tester.element(find.byType(RulesScreen))).push(
      MaterialPageRoute<void>(
        builder: (_) => const SettingsPageScreen(SettingsPage.notifications),
      ),
    );
    await settle(tester);
    final row = find.byKey(const Key('notice.accounts'));
    expect(find.text('All of them notify'), findsOneWidget);
    await tester.ensureVisible(row);
    await settle(tester);
    await tester.tap(row);
    await settle(tester);
    await tester.tap(find.byKey(const Key('notice.address.shop@example.com')));
    await settle(tester);
    expect(quietAccounts, {
      'account_ids': <Object>[],
      'addresses': [
        {'account_id': accountId, 'address': 'shop@example.com'},
      ],
    });
    // The whole account is on again, then off.
    await tester.tap(find.byKey(const Key('notice.account.$accountId')));
    await settle(tester);
    expect(quietAccounts!['addresses'], isEmpty);
    await tester.tap(find.byKey(const Key('notice.account.$accountId')));
    await settle(tester);
    expect(quietAccounts!['account_ids'], [accountId]);
    await tester.tap(find.byType(BackButton).last);
    await settle(tester);
    expect(textContaining('Not: '), findsWidgets);
  });

  testWidgets('a rule cleans up after some days', (tester) async {
    await openRules(tester);
    await tester.tap(find.byKey(const Key('rule.r1')));
    await settle(tester);
    await pick(tester, 'rule.later', 'Delete after');
    final days = find.byKey(const Key('rule.later.days'));
    await tester.enterText(days, '0');
    await tester.tap(find.byKey(const Key('rule.save')));
    await settle(tester);
    expect(writes, isEmpty);
    await tester.enterText(days, '7');
    await tester.tap(find.byKey(const Key('rule.save')));
    await settle(tester);
    expect((jsonDecode(writes.single.body)['actions'] as List).last, {
      'type': 'later',
      'then': 'trash',
      'days': 7,
    });
    expect(textContaining('Delete after 7 days'), findsWidgets);
  });

  testWidgets('an older server cannot clean up later', (tester) async {
    quietAccounts = null;
    await openRules(tester);
    await tester.tap(find.byKey(const Key('rule.r1')));
    await settle(tester);
    expect(find.byKey(const Key('rule.later')), findsNothing);
  });

  testWidgets('whether a sender notifies is a rule', (tester) async {
    await openRules(tester);
    Navigator.of(tester.element(find.byType(RulesScreen))).push(
      MaterialPageRoute<void>(
        builder: (_) => Consumer(
          builder: (context, ref, _) => TextButton(
            onPressed: () =>
                chooseSenderNotice(context, ref, 'Ads@Shop.example'),
            child: const Text('go'),
          ),
        ),
      ),
    );
    await settle(tester);
    Future<void> choose(String kind) async {
      await tester.tap(find.text('go'));
      await settle(tester);
      await tester.tap(find.byKey(Key('sender.notice.$kind')));
      await settle(tester);
    }

    await choose('silent');
    expect(rules.last['query'], 'from:=ads@shop.example');
    expect(rules.last['actions'], [
      {'type': 'silent'},
    ]);
    await choose('notify');
    expect(rules, hasLength(2));
    expect(rules.last['actions'], [
      {'type': 'notify'},
    ]);
    await choose('usual');
    expect(rules, hasLength(1));

    // Only some of it: the rule form, with the subject to fill in.
    await choose('some');
    await tester.enterText(
      find.byKey(const Key('rule.text.1')),
      'order, tracking',
    );
    await tester.tap(find.byKey(const Key('rule.save')));
    await settle(tester);
    expect(
      rules.last['query'],
      'from:=ads@shop.example -subject:(order OR tracking)',
    );
    expect(rules.last['actions'], [
      {'type': 'silent'},
    ]);
  });

  testWidgets('a Mailmux label action is shown and kept on edit', (
    tester,
  ) async {
    rules.first['actions'] = [
      {'type': 'add_label', 'label_id': 'lb-gh'},
      {'type': 'archive'},
    ];
    await openRules(tester);
    expect(
      textContaining('Mailmux label: GitHub · Skip the inbox'),
      findsWidgets,
    );

    await tester.tap(find.text('Shop'));
    await settle(tester);
    expect(find.byType(RuleEditor), findsOneWidget);
    await tester.tap(find.byKey(const Key('rule.save')));
    await settle(tester);
    final put = writes.singleWhere((r) => r.method == 'PUT');
    expect(jsonDecode(put.body)['actions'], [
      {'type': 'add_label', 'label_id': 'lb-gh'},
      {'type': 'archive'},
    ]);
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

    expect(imports.single['format'], 'gmail');
    expect(imports.single['text'], contains('<feed'));
    expect(imports.single['account_id'], isNull);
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

  testWidgets('imports Thunderbird filters; a wrong file is refused', (
    tester,
  ) async {
    var file = '<feed></feed>';
    await openRules(
      tester,
      overrides: [
        filePickerProvider.overrideWithValue(
          ({required images}) async => [
            PickedFile(
              'msgFilterRules.dat',
              Uint8List.fromList(utf8.encode(file)),
              'text/plain',
            ),
          ],
        ),
      ],
    );
    Future<void> pick() async {
      await tester.tap(find.byKey(const Key('rules.import')));
      await settle(tester);
      await tester.tap(find.text('Thunderbird'));
      await settle(tester);
      expect(textContaining('msgFilterRules.dat'), findsWidgets);
      await tester.tap(find.byKey(const Key('rules.import.pick')));
      await settle(tester);
    }

    await pick();
    expect(imports, isEmpty);
    expect(textContaining('not a filters export'), findsWidgets);

    file = 'version="9"\nname="Boss"\n';
    await pick();
    expect(imports.single['format'], 'thunderbird');
    expect(imports.single['text'], startsWith('version='));
    // The account is the first IMAP or POP3 one.
    expect(imports.single['account_id'], accountId);
  });

  testWidgets('a rule calls a webhook, tested before saving', (tester) async {
    rules = [
      {
        ...rules.single,
        'actions': [
          {'type': 'webhook', 'url': 'https://old.example/x'},
        ],
        'webhook_error': 'unreachable',
      },
    ];
    await openRules(tester);
    expect(
      find.textContaining('Webhook: old.example', findRichText: true),
      findsOneWidget,
    );
    expect(
      find.textContaining('could not be reached', findRichText: true),
      findsOneWidget,
    );
    await tester.tap(find.byKey(const Key('rule.r1')));
    await settle(tester);
    final field = find.byKey(const Key('rule.webhook'));
    await tester.scrollUntilVisible(
      field,
      200,
      scrollable: find
          .descendant(
            of: find.byType(RuleEditor),
            matching: find.byType(Scrollable),
          )
          .first,
    );
    await tester.enterText(field, 'https://bad.example/x');
    await tester.tap(find.byKey(const Key('rule.webhook.test')));
    await settle(tester);
    expect(find.textContaining('error 404'), findsWidgets);
    await tester.enterText(field, 'https://new.example/x');
    await tester.tap(find.byKey(const Key('rule.webhook.test')));
    await settle(tester);
    expect(find.text('The webhook works'), findsWidgets);
    await tester.tap(find.byKey(const Key('rule.save')));
    await settle(tester);
    expect(rules.single['actions'], [
      {'type': 'webhook', 'url': 'https://new.example/x'},
    ]);
  });
}
