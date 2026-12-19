import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/compose/compose_screen.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  final stored = {
    'server_url': 'https://mail.example.com',
    'session_token': 'tok',
  };
  late List<Map<String, dynamic>> drafts;

  http.Response route(http.Request req) {
    final p = req.url.path;
    if (p == '/api/v1/drafts' && req.method == 'POST') {
      final b = jsonDecode(req.body) as Map<String, dynamic>;
      final d = draftJson(
        'd${drafts.length}',
        subject: b['subject'] as String? ?? '',
      );
      drafts.add(d);
      return jsonResponse(d);
    }
    return switch (p) {
      '/api/v1/setup' => jsonResponse({'needs_setup': false}),
      '/api/v1/auth/me' => jsonResponse(meJson()),
      '/api/v1/accounts' => jsonResponse([accountJson()]),
      '/api/v1/threads' => jsonResponse([threadJson('t0', 'Hello')]),
      '/api/v1/drafts' => jsonResponse(drafts),
      _ => jsonResponse({'error': 'not found'}, 404),
    };
  }

  setUp(() => drafts = []);

  testWidgets('wide layouts compose in a docked window', (tester) async {
    await pumpApp(tester, stored: stored, handler: route);
    await tester.tap(find.byKey(const Key('fab.compose')));
    await settle(tester);

    // A window over the inbox, not a new page.
    expect(find.byKey(const Key('composer.window.0')), findsOneWidget);
    expect(find.text('Hello'), findsOneWidget);
    expect(find.text('New message'), findsOneWidget);
    final screen = tester.widget<ComposeScreen>(find.byType(ComposeScreen));
    expect(screen.embedded, isTrue);
    final docked = tester.getRect(find.byKey(const Key('composer.window.0')));
    expect(docked.right, 1400 - 16);
    expect(docked.bottom, 900);

    // The title follows the subject.
    await tester.enterText(find.byKey(const Key('compose.subject')), 'Plans');
    await settle(tester, 4);
    expect(find.text('Plans'), findsWidgets);

    // Minimize to the title bar, then back.
    await tester.tap(find.byKey(const Key('composer.minimize.0')));
    await settle(tester);
    expect(
      tester.getSize(find.byKey(const Key('composer.window.0'))).height,
      48,
    );
    await tester.tap(find.byKey(const Key('composer.minimize.0')));
    await settle(tester);

    // Full screen centres it over a scrim; tapping the scrim docks it.
    await tester.tap(find.byKey(const Key('composer.fullscreen.0')));
    await settle(tester);
    final full = tester.getRect(find.byKey(const Key('composer.window.0')));
    expect(full.width, greaterThan(1000));
    expect(full.center.dx, closeTo(700, 1));
    await tester.tapAt(const Offset(10, 10));
    await settle(tester);
    expect(
      tester.getRect(find.byKey(const Key('composer.window.0'))).right,
      1400 - 16,
    );

    // The text survived the moves; closing saves it as a draft.
    expect(find.text('Plans'), findsWidgets);
    await tester.tap(find.byKey(const Key('composer.close.0')));
    await settle(tester);
    expect(find.byType(ComposeScreen), findsNothing);
    expect(drafts.single['subject'], 'Plans');
  });

  testWidgets('a second window docks to the left of the first', (tester) async {
    await pumpApp(tester, stored: stored, handler: route);
    await tester.tap(find.byKey(const Key('fab.compose')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('fab.compose')));
    await settle(tester);
    final a = tester.getRect(find.byKey(const Key('composer.window.0')));
    final b = tester.getRect(find.byKey(const Key('composer.window.1')));
    expect(b.right, 1400 - 16);
    expect(a.right, lessThan(b.left));
  });

  testWidgets('phones still open the full-screen composer', (tester) async {
    await pumpApp(
      tester,
      stored: stored,
      handler: route,
      size: const Size(400, 800),
    );
    await tester.tap(find.byKey(const Key('fab.compose')));
    await settle(tester);
    expect(find.byKey(const Key('composer.window.0')), findsNothing);
    final screen = tester.widget<ComposeScreen>(find.byType(ComposeScreen));
    expect(screen.embedded, isFalse);
  });
}
