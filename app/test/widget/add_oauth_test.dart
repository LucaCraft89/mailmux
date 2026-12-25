import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/accounts/add_account_screen.dart';
import 'package:mailmux/features/shell/home_shell.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  testWidgets('Gmail and Outlook.com offer the sign-in in the browser', (
    tester,
  ) async {
    http.Response route(http.Request req) => switch (req.url.path) {
      '/api/v1/setup' => jsonResponse({'needs_setup': false}),
      '/api/v1/auth/me' => jsonResponse(meJson()),
      '/api/v1/accounts' => jsonResponse([accountJson()]),
      '/api/v1/threads' || '/api/v1/mailboxes' => jsonResponse([]),
      '/api/v1/oauth/google/status' => jsonResponse({'configured': true}),
      '/api/v1/oauth/microsoft/status' => jsonResponse({'configured': false}),
      _ => jsonResponse({'error': 'not found'}, 404),
    };
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
      size: const Size(412, 1800),
    );
    Navigator.of(
      tester.element(find.byType(HomeShell)),
    ).push(MaterialPageRoute<void>(builder: (_) => const AddAccountScreen()));
    await settle(tester);
    expect(find.byKey(const Key('add.oauth')), findsNothing);

    await tester.tap(find.text('Gmail'));
    await settle(tester);
    expect(find.byKey(const Key('add.oauth.start')), findsOneWidget);
    expect(find.byKey(const Key('add.oauth.guide')), findsOneWidget);

    // Not set up: only the guide.
    await tester.tap(find.text('Outlook.com'));
    await settle(tester);
    expect(find.text('Sign in with Microsoft'), findsOneWidget);
    expect(find.byKey(const Key('add.oauth.start')), findsNothing);
    expect(find.byKey(const Key('add.oauth.guide')), findsOneWidget);

    await tester.tap(find.text('iCloud'));
    await settle(tester);
    expect(find.byKey(const Key('add.oauth')), findsNothing);
  });
}
