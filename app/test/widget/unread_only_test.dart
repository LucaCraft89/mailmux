import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late Map<String, int> unread;
  late List<String> marked;
  late Map<String, String> allQuery;
  setUp(() {
    unread = {'t1': 1, 't2': 0, 't3': 2};
    marked = [];
  });

  http.Response handler(http.Request r) {
    final path = r.url.path.replaceFirst('/api/v1', '');
    final only = r.url.queryParameters['unread'] == 'true';
    final shown = [
      for (final e in unread.entries)
        if (!only || e.value > 0) e.key,
    ];
    switch (path) {
      case '/setup':
        return jsonResponse({'needs_setup': false});
      case '/auth/me':
        return jsonResponse(meJson());
      case '/accounts':
        return jsonResponse([accountJson()]);
      case '/prefs':
        return jsonResponse({'revision': 0, 'doc': <String, Object>{}});
      case '/threads':
        final turned = r.url.queryParameters['oldest'] == 'true';
        return jsonResponse([
          for (final id in turned ? shown.reversed : shown)
            threadJson(id, 'Subject $id', unread: unread[id]!),
        ]);
      case '/threads/ids':
        allQuery = r.url.queryParameters;
        return jsonResponse({
          'ids': shown,
          'more': false,
          'account_ids': <String>[],
        });
      case '/threads/flags':
        final ids = ((jsonDecode(r.body) as Map)['thread_ids'] as List)
            .cast<String>();
        marked.addAll(ids);
        for (final id in ids) {
          unread[id] = 0;
        }
        return jsonResponse({'changed': ids.length, 'threads': ids});
      default:
        return jsonResponse(<Object>[]);
    }
  }

  Future<void> start(WidgetTester tester) async {
    await pumpApp(
      tester,
      handler: handler,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
    );
    await settle(tester);
  }

  final filter = find.byKey(const Key('list.unread'));
  final all = find.byKey(const Key('list.markAllRead'));

  testWidgets('only unread, and back', (tester) async {
    await start(tester);
    expect(find.text('Subject t2'), findsOneWidget);
    await tester.tap(filter);
    await settle(tester);
    expect(find.text('Subject t1'), findsOneWidget);
    expect(find.text('Subject t2'), findsNothing);
    await tester.tap(filter);
    await settle(tester);
    expect(find.text('Subject t2'), findsOneWidget);
  });

  testWidgets('oldest first, and back', (tester) async {
    await start(tester);
    double y(String id) => tester.getTopLeft(find.text('Subject $id')).dy;
    final arrows = find.byKey(const Key('list.oldest'));
    expect(y('t1'), lessThan(y('t3')));
    await tester.tap(arrows);
    await settle(tester);
    expect(y('t1'), greaterThan(y('t3')));
    // Together with the other filter.
    await tester.tap(filter);
    await settle(tester);
    expect(find.text('Subject t2'), findsNothing);
    expect(y('t1'), greaterThan(y('t3')));
    await tester.tap(arrows);
    await settle(tester);
    expect(find.text('Subject t2'), findsNothing);
    expect(y('t1'), lessThan(y('t3')));
    // All of them: from the end that is shown first.
    await tester.tap(arrows);
    await settle(tester);
    await tester.tap(all);
    await settle(tester);
    expect(allQuery['oldest'], 'true');
  });

  testWidgets('marks all read, also those not loaded', (tester) async {
    await start(tester);
    await tester.tap(filter);
    await settle(tester);
    await tester.tap(all);
    await settle(tester);
    expect(marked, ['t1', 't3']);
    expect(all, findsNothing);
    await tester.tap(filter);
    await settle(tester);
    await tester.tap(filter);
    await settle(tester);
    expect(find.text('Nothing unread here.'), findsOneWidget);
    await tester.tap(find.byKey(const Key('list.showAll')));
    await settle(tester);
    expect(find.text('Subject t1'), findsOneWidget);
  });
}
