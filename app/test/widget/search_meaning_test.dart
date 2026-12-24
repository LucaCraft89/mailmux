import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<Map<String, String>> asked;
  late bool can;

  setUp(() {
    asked = [];
    can = true;
  });

  http.Response handler(http.Request r) {
    switch (r.url.path.replaceFirst('/api/v1', '')) {
      case '/setup':
        return jsonResponse({'needs_setup': false});
      case '/auth/me':
        return jsonResponse(meJson());
      case '/accounts':
        return jsonResponse([accountJson()]);
      case '/search':
        final q = r.url.queryParameters;
        asked.add(q);
        final meaning = q['meaning'] == 'true';
        return jsonResponse({
          'threads': [],
          'highlight': [],
          'meaning': can,
          if (meaning) 'by_meaning': {'pending': 1200},
        });
      default:
        return jsonResponse(<Object>[]);
    }
  }

  Future<void> search(WidgetTester tester, String q) async {
    await tester.enterText(find.byKey(const Key('search.bar')), q);
    await tester.testTextInput.receiveAction(TextInputAction.search);
    await settle(tester);
  }

  Future<void> open(WidgetTester tester) => pumpApp(
    tester,
    handler: handler,
    stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
  );

  final chip = find.byKey(const Key('search.meaning'));

  testWidgets('switches a search to meaning and back', (tester) async {
    await open(tester);
    expect(chip, findsNothing);
    await search(tester, 'electricity bill');
    expect(asked.last.containsKey('meaning'), isFalse);
    await tester.tap(chip);
    await settle(tester);
    expect(asked.last['meaning'], 'true');
    expect(asked.last['q'], 'electricity bill');
    expect(find.text('1,200 messages not indexed yet'), findsOneWidget);
    // The next search stays so.
    await search(tester, 'flight');
    expect(asked.last['q'], 'flight');
    expect(asked.last['meaning'], 'true');
    await tester.tap(chip);
    await settle(tester);
    expect(asked.last.containsKey('meaning'), isFalse);
  });

  testWidgets('is not offered where the server cannot', (tester) async {
    can = false;
    await open(tester);
    await search(tester, 'x');
    expect(asked, isNotEmpty);
    expect(chip, findsNothing);
  });
}
