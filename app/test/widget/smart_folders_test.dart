import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late Map<String, dynamic> doc;
  late List<Map<String, dynamic>> patches;
  late List<Uri> searches;

  setUp(() {
    doc = {
      'searches': {
        'a': {'name': 'Invoices', 'query': 'has:attachment invoice'},
        'bad': {'name': 'No query'},
      },
    };
    patches = [];
    searches = [];
  });

  http.Response route(http.Request req) {
    switch ((req.method, req.url.path)) {
      case (_, '/api/v1/setup'):
        return jsonResponse({'needs_setup': false});
      case (_, '/api/v1/auth/me'):
        return jsonResponse(meJson());
      case (_, '/api/v1/accounts'):
        return jsonResponse([accountJson()]);
      case ('PATCH', '/api/v1/prefs'):
        final p = jsonDecode(req.body) as Map<String, dynamic>;
        patches.add(p);
        final all = {...doc['searches'] as Map<String, dynamic>};
        for (final e in (p['searches'] as Map<String, dynamic>).entries) {
          e.value == null ? all.remove(e.key) : all[e.key] = e.value;
        }
        doc = {'searches': all};
        return jsonResponse({'revision': 1 + patches.length, 'doc': doc});
      case (_, '/api/v1/prefs'):
        return jsonResponse({'revision': 1, 'doc': doc});
      case (_, '/api/v1/search'):
        searches.add(req.url);
        return jsonResponse({
          'threads': [threadJson('t9', 'March invoice')],
          'highlight': [],
        });
      case (_, '/api/v1/threads'):
        return jsonResponse([threadJson('t1', 'Lunch?')]);
      case (_, '/api/v1/mailboxes') || (_, '/api/v1/labels'):
        return jsonResponse([]);
    }
    return jsonResponse({'error': 'not found'}, 404);
  }

  Future<void> start(WidgetTester tester) async {
    tester.view.physicalSize = const Size(1300, 1200);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
    );
    await settle(tester);
  }

  String title(WidgetTester tester) =>
      tester.widget<Text>(find.byKey(const Key('list.title'))).data!;

  testWidgets('a smart folder opens its search and can be removed', (
    tester,
  ) async {
    await start(tester);
    expect(find.text('No query'), findsNothing);
    await tester.tap(find.text('Invoices'));
    await settle(tester);
    expect(searches.last.queryParameters['q'], 'has:attachment invoice');
    expect(title(tester), 'Invoices');
    expect(find.text('has:attachment invoice'), findsOneWidget);
    expect(find.text('March invoice'), findsOneWidget);

    await tester.tap(find.byKey(const Key('search.save')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('smart.remove')));
    await settle(tester);
    expect(patches.single, {
      'searches': {'a': null},
    });
    expect(find.byKey(const Key('drawer.smart.a')), findsNothing);

    // The note about the removal covers the search bar for a moment.
    await tester.pump(const Duration(seconds: 10));
    await settle(tester);
    await tester.tap(find.byTooltip('Clear search'));
    await settle(tester);
    expect(find.text('Lunch?'), findsOneWidget);
  });

  testWidgets('a search can be saved under a name', (tester) async {
    await start(tester);
    await tester.enterText(find.byType(EditableText).first, 'from:anna');
    await tester.testTextInput.receiveAction(TextInputAction.search);
    await settle(tester);
    await tester.tap(find.byKey(const Key('search.save')));
    await settle(tester);
    await tester.enterText(find.byKey(const Key('smart.name')), 'Anna');
    await tester.tap(find.byKey(const Key('smart.save')));
    await settle(tester);
    final saved = patches.single['searches'] as Map;
    expect(saved.values.single, {'name': 'Anna', 'query': 'from:anna'});
    expect(title(tester), 'Anna');
    expect(find.text('Anna'), findsNWidgets(2));
  });
}
