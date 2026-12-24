import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/settings/agents_screen.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  testWidgets('an assistant is connected, shown its key once, and removed', (
    tester,
  ) async {
    final agents = <Map<String, dynamic>>[];
    Map<String, dynamic>? created;
    http.Response route(http.Request req) {
      switch ((req.method, req.url.path)) {
        case (_, '/api/v1/setup'):
          return jsonResponse({'needs_setup': false});
        case (_, '/api/v1/auth/me'):
          return jsonResponse(meJson());
        case (_, '/api/v1/accounts'):
          return jsonResponse([accountJson()]);
        case ('GET', '/api/v1/agents'):
          return jsonResponse(agents);
        case ('POST', '/api/v1/agents'):
          created = jsonDecode(req.body) as Map<String, dynamic>;
          agents.add({
            'id': 'g1',
            'name': created!['name'],
            'account_ids': created!['account_ids'],
            'label_ids': created!['label_ids'],
            'can_change': created!['can_change'],
            'last_used': null,
          });
          return jsonResponse({'agent': agents.last, 'key': 'mailmux_agent_x'});
        case ('PATCH', '/api/v1/agents/g1'):
          agents.first.addAll(jsonDecode(req.body) as Map<String, dynamic>);
          return jsonResponse(agents.first);
        case ('DELETE', '/api/v1/agents/g1'):
          agents.clear();
          return jsonResponse({'ok': true});
        case (_, '/api/v1/labels'):
          return jsonResponse([
            {'id': 'l1', 'name': 'For AI', 'color': null},
          ]);
        case (_, '/api/v1/threads') || (_, '/api/v1/mailboxes'):
          return jsonResponse([]);
      }
      return jsonResponse({'error': 'not found'}, 404);
    }

    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
    );
    await settle(tester);
    tester
        .state<NavigatorState>(find.byType(Navigator).first)
        .push(MaterialPageRoute<void>(builder: (_) => const AgentsScreen()));
    await settle(tester);

    await tester.tap(find.byKey(const Key('agents.add')));
    await settle(tester);
    await tester.enterText(find.byKey(const Key('agents.name')), 'Claude');
    await tester.tap(find.byKey(const Key('agents.all')));
    await settle(tester);
    // No account picked yet.
    final save = find.byKey(const Key('agents.save'));
    expect(tester.widget<FilledButton>(save).onPressed, isNull);
    await tester.tap(find.byKey(const Key('agents.account.$accountId')));
    await settle(tester);
    final limit = find.byKey(const Key('agents.limit'));
    await tester.ensureVisible(limit);
    await tester.tap(limit);
    await settle(tester);
    // No label picked yet.
    expect(tester.widget<FilledButton>(save).onPressed, isNull);
    final label = find.byKey(const Key('agents.label.l1'));
    await tester.ensureVisible(label);
    await tester.tap(label);
    await settle(tester);
    await tester.tap(save);
    await settle(tester);
    expect(created, {
      'name': 'Claude',
      'account_ids': [accountId],
      'label_ids': ['l1'],
      'can_change': false,
    });
    expect(find.text('https://mail.example.com/mcp'), findsOneWidget);
    expect(find.text('mailmux_agent_x'), findsOneWidget);
    await tester.tap(find.byKey(const Key('agents.done')));
    await settle(tester);
    expect(find.text('mailmux_agent_x'), findsNothing);
    expect(find.byKey(const Key('agents.row.g1')), findsOneWidget);
    expect(find.textContaining('Only label: For AI'), findsOneWidget);

    final change = find.byKey(const Key('agents.change.g1'));
    expect(tester.widget<SwitchListTile>(change).value, isFalse);
    await tester.tap(change);
    await settle(tester);
    expect(agents.first['can_change'], isTrue);
    expect(tester.widget<SwitchListTile>(change).value, isTrue);

    await tester.tap(find.byKey(const Key('agents.remove.g1')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('agents.remove.confirm')));
    await settle(tester);
    expect(find.byKey(const Key('agents.row.g1')), findsNothing);
  });
}
