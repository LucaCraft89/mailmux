import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/auth/session_controller.dart';
import 'package:mailmux/features/shell/search_suggestions.dart';
import 'package:mailmux/features/shell/home_shell.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<String> asked;
  setUp(() => asked = []);

  http.Response handler(http.Request r) {
    switch (r.url.path.replaceFirst('/api/v1', '')) {
      case '/setup':
        return jsonResponse({'needs_setup': false});
      case '/auth/me':
        return jsonResponse(meJson());
      case '/accounts':
        return jsonResponse([accountJson()]);
      case '/contacts':
        return jsonResponse([
          {'email': 'anna@home.example', 'name': 'Anna Rossi'},
        ]);
      case '/search':
        asked.add(r.url.queryParameters['q']!);
        return jsonResponse({'threads': [], 'highlight': []});
      default:
        return jsonResponse(<Object>[]);
    }
  }

  final bar = find.byKey(const Key('search.bar'));
  final panel = find.byKey(const Key('search.suggestions'));
  Finder row(String q) => find.byKey(Key('search.suggest.$q'));

  Future<void> open(WidgetTester tester) => pumpApp(
    tester,
    handler: handler,
    stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
  );

  testWidgets('recent searches, by tap and by keys', (tester) async {
    await open(tester);
    final container = ProviderScope.containerOf(
      tester.element(find.byType(HomeShell)),
    );
    container.read(recentSearchesProvider.notifier)
      ..add('tickets')
      ..add('invoice');
    expect(panel, findsNothing);
    await tester.tap(bar);
    await settle(tester);
    expect(row('invoice'), findsOneWidget);
    await tester.tap(row('tickets'));
    await settle(tester);
    expect(asked, ['tickets']);
    expect(panel, findsNothing);

    // The newest is first now. What is typed narrows them down.
    await tester.tap(bar);
    await tester.enterText(bar, '');
    await settle(tester);
    await tester.sendKeyEvent(LogicalKeyboardKey.arrowDown);
    await tester.sendKeyEvent(LogicalKeyboardKey.arrowDown);
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    await settle(tester);
    expect(asked.last, 'invoice');

    await tester.tap(bar);
    await tester.enterText(bar, 'tick');
    await settle(tester);
    expect(row('invoice'), findsNothing);
    await tester.tap(find.byKey(const Key('search.forget.tickets')));
    await settle(tester);
    expect(row('tickets'), findsNothing);

    expect(container.read(recentSearchesProvider), ['invoice']);
    await container.read(sessionProvider.notifier).expire();
    expect(container.read(recentSearchesProvider), isEmpty);
    await settle(tester);
  });

  testWidgets('people and filters', (tester) async {
    await open(tester);
    await tester.tap(bar);
    await tester.enterText(bar, 'invoice ann');
    await tester.pump(const Duration(milliseconds: 300));
    await settle(tester);
    await tester.tap(find.text('From Anna Rossi'));
    await settle(tester);
    expect(asked, ['invoice from:anna@home.example']);

    await tester.tap(bar);
    await settle(tester);
    await tester.tap(find.byKey(const Key('search.filter.is:unread')));
    await settle(tester);
    expect(
      tester.widget<SearchBar>(bar).controller!.text,
      'invoice from:anna@home.example is:unread ',
    );
    await tester.testTextInput.receiveAction(TextInputAction.search);
    await settle(tester);
    expect(asked.last, 'invoice from:anna@home.example is:unread');
  });

  test('the word to complete', () {
    expect(lastWord('a to:an'), (before: 'a ', operator: 'to:', word: 'an'));
    expect(lastWord('ann'), (before: '', operator: '', word: 'ann'));
    for (final t in ['"ann', 'x -ann', 'subject:ann', 'from:(a ann)']) {
      expect(lastWord(t), isNull, reason: t);
    }
    expect(toggleFilter('a is:unread b', 'is:unread'), 'a b ');
    expect(toggleFilter('is:unread', 'is:unread'), '');
  });
}
