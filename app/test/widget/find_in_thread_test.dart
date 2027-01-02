import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/mail/find_bar.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  final asked = <String>{};
  http.Response route(http.Request req) {
    final p = req.url.path;
    if (p.startsWith('/api/v1/messages/')) {
      final n = int.parse(p.split('/').last.substring(1));
      asked.add('m$n');
      return jsonResponse({
        'id': 'm$n',
        'thread_id': 't1',
        'account_id': accountId,
        'subject': 'Hello',
        'text': n == 1
            ? 'The invoice.\n${'line\n\n' * 60}Another INVOICE'
            : 'Nothing here',
      });
    }
    return switch (p) {
      '/api/v1/setup' => jsonResponse({'needs_setup': false}),
      '/api/v1/auth/me' => jsonResponse(meJson()),
      '/api/v1/accounts' => jsonResponse([accountJson()]),
      '/api/v1/threads' => jsonResponse([threadJson('t1', 'Hello')]),
      '/api/v1/threads/t1' => jsonResponse([
        for (var i = 0; i < 30; i++)
          {
            'id': 'm$i',
            'thread_id': 't1',
            'account_id': accountId,
            'subject': 'Hello',
            'from_name': 'Anna',
            'from_addr': 'anna@x.example',
            'date': '2026-01-01T10:${10 + i}:00Z',
            'snippet': 'x',
            'is_seen': true,
          },
      ]),
      '/api/v1/mailboxes' => jsonResponse([]),
      _ => jsonResponse({'error': 'not found'}, 404),
    };
  }

  Future<void> start(WidgetTester tester, Size size) async {
    await pumpApp(
      tester,
      handler: route,
      size: size,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
    );
    await settle(tester);
    await tester.tap(textContaining('Hello').first);
    await settle(tester);
  }

  String at(WidgetTester tester) =>
      tester.widget<Text>(find.byKey(const Key('findBar.at'))).data!;

  testWidgets('finds in folded messages too, and goes to each', (tester) async {
    await start(tester, const Size(1400, 900));
    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyF);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    await settle(tester);
    expect(find.byType(FindBar), findsOneWidget);

    await tester.enterText(find.byKey(const Key('findBar.text')), 'invoice');
    await settle(tester);
    expect(asked.length, 30);
    expect(at(tester), '1 of 2');
    final first = find.textContaining('The invoice', findRichText: true).first;
    expect(tester.getTopLeft(first).dy, inInclusiveRange(0, 800));

    // Enter goes on, and the keyboard stays.
    final list = find
        .ancestor(of: first, matching: find.byType(Scrollable))
        .last;
    double scrolled() => tester.state<ScrollableState>(list).position.pixels;
    final before = scrolled();
    await tester.testTextInput.receiveAction(TextInputAction.search);
    await settle(tester);
    expect(at(tester), '2 of 2');
    expect(scrolled(), greaterThan(before));
    await tester.tap(find.byKey(const Key('findBar.next')));
    await settle(tester);
    expect(at(tester), '1 of 2');

    await tester.enterText(find.byKey(const Key('findBar.text')), 'zebra');
    await settle(tester);
    expect(at(tester), 'Nothing found');

    await tester.sendKeyEvent(LogicalKeyboardKey.escape);
    await settle(tester);
    expect(find.byType(FindBar), findsNothing);
    expect(textContaining('Anna'), findsWidgets);
  });

  testWidgets('on a phone it is in the menu', (tester) async {
    await start(tester, const Size(400, 800));
    await tester.tap(find.byKey(const Key('action.more')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('menu.find')));
    await settle(tester);
    expect(find.byType(FindBar), findsOneWidget);
  });
}
