import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<http.Request> reqs;
  setUp(() => reqs = []);

  http.Response route(http.Request req) {
    switch ((req.method, req.url.path)) {
      case (_, '/api/v1/setup'):
        return jsonResponse({'needs_setup': false});
      case (_, '/api/v1/auth/me'):
        return jsonResponse(meJson());
      case (_, '/api/v1/accounts'):
        return jsonResponse([accountJson()]);
      case (_, '/api/v1/mailboxes'):
        return jsonResponse([
          for (final n in ['Projects', 'Receipts'])
            {
              'id': 'mb-$n',
              'account_id': accountId,
              'remote_id': n,
              'name': n,
              'role': 'custom',
            },
        ]);
      case (_, '/api/v1/prefs'):
        return jsonResponse({
          'revision': 1,
          'doc': {
            'inbox': {'tabs': false},
          },
        });
      case (_, '/api/v1/unread'):
        return jsonResponse({
          'total': 1,
          'accounts': {accountId: 1},
          'groups': {},
          'categories': {},
          'labels': {'L1': 3},
        });
      case ('GET', '/api/v1/labels'):
        return jsonResponse([
          {'id': 'L1', 'name': 'Work', 'color': 'teal'},
          {'id': 'L2', 'name': 'Travel', 'color': null},
        ]);
      case ('POST', '/api/v1/threads/labels'):
        return jsonResponse({'changed': 1});
      case (_, '/api/v1/threads'):
        final labelled = {
          ...threadJson('t1', 'Quarterly plan'),
          'labels': ['L1'],
        };
        if (req.url.queryParameters['label'] == 'L1') {
          return jsonResponse([labelled]);
        }
        return jsonResponse([labelled, threadJson('t2', 'Lunch?')]);
    }
    return jsonResponse({'error': 'not found'}, 404);
  }

  testWidgets('labels show on rows and in the drawer, and can be put on', (
    tester,
  ) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
      requests: reqs,
    );
    await settle(tester);

    expect(find.byKey(const Key('labelChip.L1')), findsOneWidget);
    expect(find.byKey(const Key('drawer.label.L1')), findsOneWidget);
    expect(find.text('3'), findsWidgets);

    // Open the label: the list asks for it, and its own chip is not shown.
    await tester.tap(find.byKey(const Key('drawer.label.L1')));
    await settle(tester);
    expect(
      reqs.any(
        (r) =>
            r.url.path == '/api/v1/threads' &&
            r.url.queryParameters['label'] == 'L1',
      ),
      isTrue,
    );
    expect(find.text('Lunch?'), findsNothing);
    // The drawer marks the label, not another entry.
    final drawer = tester.widget<NavigationDrawer>(
      find.byType(NavigationDrawer),
    );
    final dests = tester
        .widgetList<NavigationDrawerDestination>(
          find.bySubtype<NavigationDrawerDestination>(),
        )
        .toList();
    expect(dests[drawer.selectedIndex!].key, const Key('drawer.label.L1'));
    expect(find.byKey(const Key('labelChip.L1')), findsNothing);

    // Back to the inbox; label "Lunch?" with Travel.
    await tester.tap(find.byKey(const Key('drawer.folder.inbox')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('select.t2')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('bulk.more')));
    await settle(tester, 4);
    await tester.tap(find.byKey(const Key('bulk.label')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('labels.pick.L2')));
    await tester.tap(find.byKey(const Key('labels.apply')));
    await settle(tester);
    final post = reqs.lastWhere((r) => r.url.path == '/api/v1/threads/labels');
    expect(jsonDecode(post.body), {
      'thread_ids': ['t2'],
      'label_id': 'L2',
      'add': true,
    });
    expect(find.text('Labels updated'), findsOneWidget);
  });
}
