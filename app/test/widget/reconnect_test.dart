import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/features/accounts/add_account_screen.dart';
import 'package:mailmux/features/shell/home_shell.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  const oldPin = 'aa';
  final newSmtpPin = 'cd' * 32;

  testWidgets(
    'reconnect prefills the stored settings, keeps the password and pins '
    'the certificate of the server that presented it',
    (tester) async {
      final puts = <Map<String, dynamic>>[];
      http.Response route(http.Request req) {
        final p = req.url.path;
        if (p == '/api/v1/accounts/$accountId/config') {
          if (req.method == 'GET') {
            return jsonResponse({
              'host': 'imap.example.com',
              'port': 993,
              'security': 'tls',
              'username': 'me',
              'auth': {'method': 'password'},
              'pinned_fingerprint': oldPin,
              'include_folders': ['INBOX', 'Work'],
              'smtp': {
                'host': 'smtp.example.com',
                'port': 587,
                'security': 'starttls',
                'pinned_fingerprint': oldPin,
              },
            });
          }
          final body = jsonDecode(req.body) as Map<String, dynamic>;
          puts.add(body);
          if (puts.length == 1) {
            return jsonResponse({
              'error': 'untrusted_certificate:smtp:$newSmtpPin',
            }, 409);
          }
          return jsonResponse({'ok': true});
        }
        switch (p) {
          case '/api/v1/setup':
            return jsonResponse({'needs_setup': false});
          case '/api/v1/auth/me':
            return jsonResponse(meJson());
          case '/api/v1/accounts':
            return jsonResponse([accountJson()]);
          case '/api/v1/threads':
            return jsonResponse([]);
          case '/api/v1/mailboxes':
            return jsonResponse([]);
        }
        return jsonResponse({'error': 'not found'}, 404);
      }

      await pumpApp(
        tester,
        stored: {
          'server_url': 'https://mail.example.com',
          'session_token': 't',
        },
        handler: route,
      );
      final account = Account.fromJson({
        ...accountJson(),
        'status': 'needs_reauth',
        'status_detail':
            'untrusted certificate for smtp server smtp.example.com',
      });
      Navigator.of(tester.element(find.byType(HomeShell))).push(
        MaterialPageRoute<void>(
          builder: (_) => AddAccountScreen(reauthFor: account),
        ),
      );
      await settle(tester);

      expect(find.byKey(const Key('add.statusDetail')), findsOneWidget);
      String field(String key) =>
          tester.widget<TextFormField>(find.byKey(Key(key))).controller!.text;
      expect(field('add.imapHost'), 'imap.example.com');
      expect(field('add.smtpHost'), 'smtp.example.com');
      expect(field('add.smtpPort'), '587');
      expect(field('add.username'), 'me');
      expect(field('add.password'), '');

      final save = find.byKey(const Key('add.submit'));
      await tester.scrollUntilVisible(
        save,
        300,
        scrollable: find
            .descendant(
              of: find.byType(AddAccountScreen),
              matching: find.byType(Scrollable),
            )
            .first,
      );
      await tester.tap(save);
      await settle(tester);
      expect(find.byKey(const Key('cert.dialog')), findsOneWidget);
      await tester.tap(find.byKey(const Key('cert.trust')));
      await settle(tester);

      expect(puts, hasLength(2));
      final last = puts.last;
      expect(last['auth'], {'method': 'password', 'password': ''});
      expect(last['include_folders'], ['INBOX', 'Work']);
      expect(last['pinned_fingerprint'], oldPin);
      expect(last['smtp']['pinned_fingerprint'], newSmtpPin);
      expect(last['smtp']['security'], 'starttls');
      expect(find.byType(AddAccountScreen), findsNothing);
    },
  );
}
