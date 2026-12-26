import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/auth/login_screen.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  Map<String, String> loggedIn() => {
    'server_url': 'https://mail.example.com',
    'session_token': 'tok',
  };

  test('second-factor code accepts 6 digits or a recovery code', () {
    expect(isSecondFactorCode('123456'), isTrue);
    expect(isSecondFactorCode(' 123456 '), isTrue);
    expect(isSecondFactorCode('abcde-fghjk'), isTrue);
    expect(isSecondFactorCode('ABCDE FGHJK'), isTrue);
    expect(isSecondFactorCode('12345'), isFalse);
    expect(isSecondFactorCode('1234567'), isFalse);
    expect(isSecondFactorCode('abcde-fgh'), isFalse);
  });

  group('settings', () {
    late List<http.Request> reqs;
    late Map<String, dynamic> me;

    http.Response handler(http.Request req) {
      final p = req.url.path;
      Map<String, dynamic> body() =>
          req.body.isEmpty ? {} : jsonDecode(req.body) as Map<String, dynamic>;
      switch (p) {
        case '/api/v1/setup':
          return jsonResponse({'needs_setup': false});
        case '/api/v1/auth/me':
          return jsonResponse(me);
        case '/api/v1/accounts' || '/api/v1/auth/sessions':
          return jsonResponse([]);
        case '/api/v1/push/subscriptions' || '/api/v1/threads':
          return jsonResponse([]);
        case '/api/v1/auth/totp':
          return jsonResponse({
            'secret': 'JBSWY3DPEHPK3PXP',
            'otpauth_uri': 'otpauth://totp/Mailmux:me?secret=JBSWY3DPEHPK3PXP',
          });
        case '/api/v1/auth/totp/confirm':
          if (body()['password'] != 'right password') {
            return jsonResponse({'error': 'wrong_password'}, 400);
          }
          me = meJson(totp: true, recoveryCodes: 10);
          return jsonResponse({
            'recovery_codes': [for (var i = 0; i < 10; i++) 'abcde-fgh${i}k'],
          });
        case '/api/v1/auth/totp/disable':
          if (body()['code'] != '654321') {
            return jsonResponse({'error': 'wrong_code'}, 400);
          }
          me = meJson();
          return jsonResponse({'ok': true});
      }
      return jsonResponse({'error': 'not found'}, 404);
    }

    Future<void> openSecurity(WidgetTester tester) async {
      reqs = [];
      await pumpApp(
        tester,
        stored: loggedIn(),
        requests: reqs,
        handler: handler,
        size: const Size(1400, 4000),
      );
      await tester.tap(find.text('Settings'));
      await settle(tester);
    }

    testWidgets('enrol asks for the password and shows recovery codes', (
      tester,
    ) async {
      me = meJson();
      await openSecurity(tester);
      await tester.tap(find.byKey(const Key('totp.enable')));
      await settle(tester);

      await tester.enterText(
        find.byKey(const Key('totp.enroll.code')),
        '123456',
      );
      await tester.enterText(
        find.byKey(const Key('totp.enroll.password')),
        'wrong',
      );
      await tester.tap(find.byKey(const Key('totp.enroll.confirm')));
      await settle(tester);
      expect(find.text('Wrong password'), findsOneWidget);

      await tester.enterText(
        find.byKey(const Key('totp.enroll.password')),
        'right password',
      );
      await tester.tap(find.byKey(const Key('totp.enroll.confirm')));
      await settle(tester);
      final sent = jsonDecode(
        reqs.lastWhere((r) => r.url.path == '/api/v1/auth/totp/confirm').body,
      );
      expect(sent, {
        'secret': 'JBSWY3DPEHPK3PXP',
        'code': '123456',
        'password': 'right password',
      });

      expect(find.text('Save your recovery codes'), findsOneWidget);
      expect(
        tester.widget<SelectableText>(find.byKey(const Key('totp.codes'))).data,
        contains('abcde-fgh0k'),
      );
      await tester.tap(find.byKey(const Key('totp.codes.saved')));
      await settle(tester);
      expect(find.text('Save your recovery codes'), findsNothing);
      expect(find.text('10 recovery codes left'), findsOneWidget);
      expect(find.byKey(const Key('totp.disable')), findsOneWidget);
    });

    testWidgets('low recovery codes warn; turning off needs a right code', (
      tester,
    ) async {
      me = meJson(totp: true, recoveryCodes: 2);
      await openSecurity(tester);
      expect(
        find.text('Only 2 recovery codes left: make new ones'),
        findsOneWidget,
      );

      await tester.ensureVisible(find.byKey(const Key('totp.disable')));
      await settle(tester);
      await tester.tap(find.byKey(const Key('totp.disable')));
      await settle(tester);
      await tester.enterText(
        find.byKey(const Key('totp.reauth.password')),
        'right password',
      );
      await tester.enterText(
        find.byKey(const Key('totp.reauth.code')),
        '111111',
      );
      await tester.tap(find.byKey(const Key('totp.reauth.submit')));
      await settle(tester);
      expect(
        find.text('Enter a 6-digit code or a recovery code'),
        findsOneWidget,
      );

      await tester.enterText(
        find.byKey(const Key('totp.reauth.code')),
        '654321',
      );
      await tester.tap(find.byKey(const Key('totp.reauth.submit')));
      await settle(tester);
      expect(find.byKey(const Key('totp.enable')), findsOneWidget);
      expect(find.text('Two-step verification is off'), findsOneWidget);
    });
  });

  testWidgets('admin can reset a user\'s two-step verification', (
    tester,
  ) async {
    final reqs = <http.Request>[];
    var bobTotp = true;
    await pumpApp(
      tester,
      stored: loggedIn(),
      requests: reqs,
      handler: (req) => switch (req.url.path) {
        '/api/v1/setup' => jsonResponse({'needs_setup': false}),
        '/api/v1/auth/me' => jsonResponse(meJson()),
        '/api/v1/accounts' || '/api/v1/threads' => jsonResponse([]),
        '/api/v1/admin/users' => jsonResponse([
          meJson(),
          {
            'id': 'u2',
            'email': 'bob@example.com',
            'display_name': '',
            'role': 'user',
            'totp_enabled': bobTotp,
            'recovery_codes_left': 0,
          },
        ]),
        '/api/v1/admin/users/u2/totp/reset' => () {
          bobTotp = false;
          return jsonResponse({'ok': true});
        }(),
        _ => jsonResponse({'error': 'not found'}, 404),
      },
    );
    await tester.tap(find.text('Administration'));
    await settle(tester);
    await tester.tap(find.byKey(const Key('admin.user.u2')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('admin.resetTotp.u2')));
    await settle(tester);
    expect(
      textContaining('bob@example.com will be able to sign in'),
      findsWidgets,
    );
    await tester.tap(find.byKey(const Key('admin.resetTotp.confirm')));
    await settle(tester);
    expect(
      reqs.where(
        (r) =>
            r.url.path == '/api/v1/admin/users/u2/totp/reset' &&
            r.method == 'POST',
      ),
      hasLength(1),
    );
    expect(find.byIcon(Icons.verified_user), findsNothing);
    expect(find.text('Two-step verification reset'), findsOneWidget);
  });

  testWidgets('admin removes a user after typing their own password', (
    tester,
  ) async {
    var bob = true;
    final bodies = <String>[];
    await pumpApp(
      tester,
      stored: loggedIn(),
      handler: (req) => switch ((req.method, req.url.path)) {
        (_, '/api/v1/setup') => jsonResponse({'needs_setup': false}),
        (_, '/api/v1/auth/me') => jsonResponse(meJson()),
        (_, '/api/v1/accounts' || '/api/v1/threads') => jsonResponse([]),
        (_, '/api/v1/admin/users') => jsonResponse([
          meJson(),
          if (bob)
            {
              'id': 'u2',
              'email': 'bob@example.com',
              'display_name': '',
              'role': 'user',
            },
        ]),
        ('DELETE', '/api/v1/admin/users/u2') => () {
          bodies.add(req.body);
          if (!req.body.contains('right')) {
            return jsonResponse({'error': 'wrong_password'}, 400);
          }
          bob = false;
          return jsonResponse({'ok': true, 'done': true});
        }(),
        _ => jsonResponse({'error': 'not found'}, 404),
      },
    );
    await tester.tap(find.text('Administration'));
    await settle(tester);
    // Nobody removes themselves.
    await tester.tap(find.byKey(Key('admin.user.${meJson()['id']}')));
    await settle(tester);
    expect(find.text('Remove user'), findsNothing);
    await tester.tapAt(const Offset(5, 5));
    await settle(tester);

    await tester.tap(find.byKey(const Key('admin.user.u2')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('admin.deleteUser.u2')));
    await settle(tester);
    final field = find.byKey(const Key('admin.deleteUser.password'));
    final confirm = find.byKey(const Key('admin.deleteUser.confirm'));
    await tester.enterText(field, 'a guess');
    await settle(tester);
    await tester.tap(confirm);
    await settle(tester);
    expect(find.text('Wrong password'), findsOneWidget);
    await tester.enterText(field, 'the right one');
    await settle(tester);
    await tester.tap(confirm);
    await settle(tester);
    expect(bodies, hasLength(2));
    expect(find.text('bob@example.com was removed'), findsOneWidget);
    expect(find.text('bob@example.com'), findsNothing);
  });
}
