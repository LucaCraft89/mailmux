import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/features/accounts/add_account_screen.dart';
import 'package:mailmux/features/shell/home_shell.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<(String, Map<String, dynamic>)> sent;
  final jmap = {...accountJson(), 'provider': 'jmap'};

  http.Response route(http.Request req) {
    final path = req.url.path.replaceFirst('/api/v1', '');
    if (req.method == 'POST' || req.method == 'PUT') {
      sent.add((
        '${req.method} $path',
        jsonDecode(req.body) as Map<String, dynamic>,
      ));
      return jsonResponse(req.method == 'POST' ? jmap : {'ok': true});
    }
    return switch (path) {
      '/setup' => jsonResponse({'needs_setup': false}),
      '/auth/me' => jsonResponse(meJson()),
      '/accounts' => jsonResponse([accountJson()]),
      _ when path.endsWith('/config') => jsonResponse({
        'url': 'https://mail.example.com',
        'email': 'me@example.com',
        'username': 'me',
        'auth': {'method': 'password'},
      }),
      _ => jsonResponse(<Object>[]),
    };
  }

  setUp(() => sent = []);

  Future<Future<void> Function(Finder)> open(
    WidgetTester tester, {
    Account? reauth,
  }) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
    );
    Navigator.of(tester.element(find.byType(HomeShell))).push(
      MaterialPageRoute<void>(
        builder: (_) => AddAccountScreen(reauthFor: reauth),
      ),
    );
    await settle(tester);
    final scrollable = find
        .descendant(
          of: find.byType(AddAccountScreen),
          matching: find.byType(Scrollable),
        )
        .first;
    return (Finder f) async {
      await tester.scrollUntilVisible(f, 200, scrollable: scrollable);
      await settle(tester);
    };
  }

  testWidgets('Fastmail is added over JMAP with a token', (tester) async {
    final show = await open(tester);
    await tester.tap(find.text('Fastmail'));
    await settle(tester);
    expect(find.byKey(const Key('add.imapHost')), findsNothing);
    await show(find.byKey(const Key('add.email')));
    await tester.enterText(find.byKey(const Key('add.email')), 'me@fm.example');
    await show(find.byKey(const Key('add.password')));
    expect(find.byKey(const Key('add.username')), findsNothing);
    expect(find.text('API token'), findsNWidgets(2));
    await tester.enterText(find.byKey(const Key('add.password')), 'fmu1-x');
    await show(find.byKey(const Key('add.submit')));
    await tester.tap(find.byKey(const Key('add.submit')));
    await settle(tester);
    final (call, body) = sent.single;
    expect((call, body['provider']), ('POST /accounts', 'jmap'));
    expect(body['email'], 'me@fm.example');
    expect(body['config'], {
      'url': 'https://api.fastmail.com/jmap/session',
      'email': 'me@fm.example',
      'username': '',
      'auth': {'method': 'password', 'password': 'fmu1-x'},
    });
    expect(find.byType(AddAccountScreen), findsNothing);
  });

  testWidgets(
    'the protocol can be changed, and other presets go back to IMAP',
    (tester) async {
      final show = await open(tester);
      String host() => tester
          .widget<TextFormField>(find.byKey(const Key('add.imapHost')))
          .controller!
          .text;
      await tester.tap(find.text('Fastmail'));
      await settle(tester);
      await show(find.text('IMAP'));
      await tester.tap(find.text('IMAP'));
      await settle(tester);
      await show(find.byKey(const Key('add.imapHost')));
      expect(host(), 'imap.fastmail.com');
      await tester.drag(find.byType(ListView).last, const Offset(0, 2000));
      await settle(tester);
      await tester.tap(find.text('Fastmail'));
      await settle(tester);
      await tester.tap(find.text('iCloud'));
      await settle(tester);
      await show(find.byKey(const Key('add.imapHost')));
      expect(host(), 'imap.mail.me.com');
    },
  );

  testWidgets('an Exchange server is added with a username', (tester) async {
    final show = await open(tester);
    await show(find.text('Exchange'));
    await tester.tap(find.text('Exchange'));
    await settle(tester);
    Future<void> enter(String key, String text) async {
      await show(find.byKey(Key(key)));
      await tester.enterText(find.byKey(Key(key)), text);
    }

    await enter('add.email', 'me@corp.example');
    await enter('add.ewsUrl', 'mail.corp.example');
    expect(find.byKey(const Key('add.jmapSignIn')), findsNothing);
    await enter('add.username', r'CORP\me');
    await enter('add.password', 'pw');
    expect(find.byKey(const Key('add.smtpHost')), findsNothing);
    await show(find.byKey(const Key('add.submit')));
    await tester.tap(find.byKey(const Key('add.submit')));
    await settle(tester);
    final (call, body) = sent.single;
    expect((call, body['provider']), ('POST /accounts', 'ews'));
    expect(body['config'], {
      'url': 'mail.corp.example',
      'email': 'me@corp.example',
      'username': r'CORP\me',
      'auth': {'method': 'password', 'password': 'pw'},
    });
  });

  testWidgets('reconnecting keeps the password at the same server only', (
    tester,
  ) async {
    final show = await open(tester, reauth: Account.fromJson(jmap));
    await show(find.byKey(const Key('add.username')));
    final submit = find.byKey(const Key('add.submit'));
    final url = find.byKey(const Key('add.jmapUrl'));
    await show(submit);
    await tester.enterText(url, 'https://other.example');
    await tester.tap(submit);
    await settle(tester);
    expect(sent, isEmpty);
    await tester.enterText(url, 'https://mail.example.com');
    await tester.tap(submit);
    await settle(tester);
    final (call, body) = sent.single;
    expect(call, 'PUT /accounts/${jmap['id']}/config');
    expect((body['username'], body['auth']['password']), ('me', ''));
  });
}
