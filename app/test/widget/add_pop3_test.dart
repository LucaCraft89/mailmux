import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/accounts/add_account_screen.dart';
import 'package:mailmux/features/shell/home_shell.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  testWidgets('POP3: preset servers, retention, and provider pop3', (
    tester,
  ) async {
    final posts = <Map<String, dynamic>>[];
    http.Response route(http.Request req) {
      switch (req.url.path) {
        case '/api/v1/setup':
          return jsonResponse({'needs_setup': false});
        case '/api/v1/auth/me':
          return jsonResponse(meJson());
        case '/api/v1/accounts':
          if (req.method == 'POST') {
            posts.add(jsonDecode(req.body) as Map<String, dynamic>);
            return jsonResponse({...accountJson(), 'provider': 'pop3'});
          }
          return jsonResponse([accountJson()]);
        case '/api/v1/threads':
        case '/api/v1/mailboxes':
          return jsonResponse([]);
      }
      return jsonResponse({'error': 'not found'}, 404);
    }

    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
      // Every field on screen at once.
      size: const Size(1000, 1800),
    );
    Navigator.of(
      tester.element(find.byType(HomeShell)),
    ).push(MaterialPageRoute<void>(builder: (_) => const AddAccountScreen()));
    await settle(tester);
    String field(String key) =>
        tester.widget<TextFormField>(find.byKey(Key(key))).controller!.text;
    final scrollable = find
        .descendant(
          of: find.byType(AddAccountScreen),
          matching: find.byType(Scrollable),
        )
        .first;
    Future<void> show(Finder f) async {
      await tester.scrollUntilVisible(f, 200, scrollable: scrollable);
      await settle(tester);
    }

    await tester.tap(find.text('Gmail'));
    await settle(tester);
    expect(field('add.imapHost'), 'imap.gmail.com');

    await show(find.text('POP3'));
    await tester.tap(find.text('POP3'));
    await settle(tester);
    expect(field('add.imapHost'), 'pop.gmail.com');
    expect(field('add.imapPort'), '995');

    // A provider without POP3 says so.
    await show(find.text('iCloud'));
    await tester.tap(find.text('iCloud'));
    await settle(tester);
    expect(find.byKey(const Key('add.pop3NoPreset')), findsOneWidget);
    await tester.tap(find.text('Gmail'));
    await settle(tester);
    expect(find.byKey(const Key('add.pop3NoPreset')), findsNothing);

    await show(find.byKey(const Key('add.email')));
    await tester.enterText(find.byKey(const Key('add.email')), 'me@gmail.com');
    await tester.enterText(find.byKey(const Key('add.password')), 'pw');
    await show(find.byKey(const Key('add.leaveOnServer')));
    await tester.tap(find.byKey(const Key('add.leaveOnServer')));
    await settle(tester);
    await show(find.byKey(const Key('add.deleteDays')));
    await tester.enterText(find.byKey(const Key('add.deleteDays')), '7');

    final submit = find.byKey(const Key('add.submit'));
    await show(submit);
    await tester.tap(submit);
    await settle(tester);

    expect(posts, hasLength(1));
    final body = posts.single;
    expect(body['provider'], 'pop3');
    expect(body['email'], 'me@gmail.com');
    final config = body['config'] as Map<String, dynamic>;
    expect(config['host'], 'pop.gmail.com');
    expect(config['port'], 995);
    expect(config['username'], 'me@gmail.com');
    expect(config['delete_after_days'], 7);
    expect(config['smtp']['host'], 'smtp.gmail.com');
    expect(find.byType(AddAccountScreen), findsNothing);
  });
}
