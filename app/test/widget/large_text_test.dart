import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

/// A row or window that does not fit throws in a test.
void main() {
  http.Response handler(http.Request r) => switch (r.url.path) {
    '/api/v1/setup' => jsonResponse({'needs_setup': false}),
    '/api/v1/auth/me' => jsonResponse(meJson()),
    '/api/v1/accounts' => jsonResponse([accountJson()]),
    '/api/v1/drafts' when r.method == 'POST' => jsonResponse({
      'id': 'd1',
      'revision': 1,
    }),
    '/api/v1/threads' ||
    '/api/v1/drafts' ||
    '/api/v1/outbox' => jsonResponse(<Object>[]),
    _ => jsonResponse({'error': 'not found'}, 404),
  };
  const stored = {
    'server_url': 'https://mail.example.com',
    'session_token': 't',
  };

  Future<void> start(WidgetTester tester, Size size) async {
    // The letters of the app; those of tests are twice as wide.
    final inter = FontLoader('Inter')
      ..addFont(rootBundle.load('assets/fonts/Inter-Regular.otf'))
      ..addFont(rootBundle.load('assets/fonts/Inter-Medium.otf'));
    await tester.runAsync(inter.load);
    tester.platformDispatcher.textScaleFactorTestValue = 1.5;
    addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
    await pumpApp(tester, handler: handler, stored: stored, size: size);
  }

  testWidgets('"Send" stays in the bar of a phone', (tester) async {
    await start(tester, const Size(340, 700));
    await tester.tap(find.byType(FloatingActionButton));
    await settle(tester);
    await tester.enterText(find.byKey(const Key('compose.subject')), 'Hi');
    await tester.pump(const Duration(seconds: 3));
    await settle(tester);
    expect(find.byKey(const Key('compose.saveStatus')), findsOneWidget);
    final send = tester.getRect(find.byKey(const Key('compose.send')));
    expect(send.right, lessThanOrEqualTo(340));
    final back = tester.getRect(find.byType(CloseButton));
    final discard = tester.getRect(find.byKey(const Key('compose.discard')));
    expect(discard.left, greaterThanOrEqualTo(back.right - 8));
  });

  testWidgets('the shortcuts scroll in a low window', (tester) async {
    await start(tester, const Size(1000, 420));
    await tester.sendKeyEvent(LogicalKeyboardKey.slash, character: '?');
    await settle(tester);
    expect(find.text('Keyboard shortcuts'), findsWidgets);
    expect(find.text('Close').hitTestable(), findsOneWidget);
  });

  testWidgets('all folders can be reached on a phone held sideways', (
    tester,
  ) async {
    await start(tester, const Size(880, 400));
    await tester.scrollUntilVisible(
      find.text('Trash'),
      100,
      scrollable: find
          .descendant(
            of: find.byType(NavigationRail),
            matching: find.byType(Scrollable),
          )
          .first,
    );
    await settle(tester);
    await tester.tap(find.text('Trash'));
    await settle(tester);
    expect(find.text('Trash'), findsNWidgets(2));
  });
}
