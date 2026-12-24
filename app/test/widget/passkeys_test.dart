import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/api/json.dart';
import 'package:mailmux/core/passkeys/passkeys.dart';
import 'package:mailmux/features/settings/passkey_settings.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

class FakePasskeys implements Passkeys {
  bool cancel = false;
  Json? options;

  @override
  bool get supported => true;

  Future<Json> _answer(Json o) async {
    options = o;
    if (cancel) throw const PasskeyCancelled();
    return {'id': 'cred'};
  }

  @override
  Future<Json> create(Json options) => _answer(options);
  @override
  Future<Json> get(Json options) => _answer(options);
}

void main() {
  late FakePasskeys device;
  late List<http.Request> requests;
  late bool available;
  late bool accept;
  late List<Map<String, dynamic>> keys;

  setUp(() {
    device = FakePasskeys();
    requests = [];
    available = accept = true;
    keys = [];
  });

  http.Response handler(http.Request r) {
    Json body() => jsonDecode(r.body) as Json;
    final path = r.url.path.replaceFirst('/api/v1', '');
    switch ((r.method, path)) {
      case (_, '/setup'):
        return jsonResponse({'needs_setup': false, 'passkeys': available});
      case (_, '/auth/me'):
        return jsonResponse(meJson());
      case (_, '/auth/passkeys/login') || ('POST', '/auth/passkeys'):
        if (r.body.isNotEmpty && body()['password'] == 'wrong') {
          return jsonResponse({'error': 'wrong_password'}, 400);
        }
        return jsonResponse({
          'id': 'c1',
          'options': {'challenge': 'AAAA'},
        });
      case (_, '/auth/passkeys/login/confirm'):
        return accept
            ? jsonResponse({'token': 'tok', 'user': meJson()})
            : jsonResponse({'error': 'unauthorized'}, 401);
      case (_, '/auth/passkeys/confirm'):
        keys.add({'id': 'k1', 'name': body()['name']});
        return jsonResponse(keys.last);
      case ('DELETE', '/auth/passkeys/k1'):
        keys.clear();
        return jsonResponse({'ok': true});
      default:
        return jsonResponse(path == '/auth/passkeys' ? keys : <Object>[]);
    }
  }

  Future<void> open(WidgetTester tester, {bool loggedIn = false}) => pumpApp(
    tester,
    handler: handler,
    requests: requests,
    size: const Size(1400, 2800),
    stored: {
      'server_url': 'https://mail.example.com',
      if (loggedIn) 'session_token': 'tok',
    },
    overrides: [passkeysProvider.overrideWithValue(device)],
  );

  const button = Key('login.passkey');
  Future<void> tap(WidgetTester tester, Finder f) async {
    await tester.ensureVisible(f);
    await tester.pump();
    await tester.tap(f);
    await settle(tester);
  }

  testWidgets('logs in without email or password', (tester) async {
    await open(tester);
    await tap(tester, find.byKey(button));
    expect(device.options, {'challenge': 'AAAA'});
    final sent = requests.lastWhere(
      (r) => r.url.path.endsWith('/login/confirm'),
    );
    expect(jsonDecode(sent.body), containsPair('credential', {'id': 'cred'}));
    expect(find.byKey(button), findsNothing);
    expect(find.byKey(const Key('login.email')), findsNothing);
  });

  testWidgets('a cancelled or refused passkey stays on the login', (
    tester,
  ) async {
    device.cancel = true;
    await open(tester);
    await tap(tester, find.byKey(button));
    expect(find.byKey(const Key('login.error')), findsNothing);
    device.cancel = false;
    accept = false;
    await tap(tester, find.byKey(button));
    expect(find.text('That passkey was not accepted'), findsOneWidget);
  });

  testWidgets('is hidden when the server cannot take passkeys', (tester) async {
    available = false;
    await open(tester);
    expect(find.byKey(const Key('login.submit')), findsOneWidget);
    expect(find.byKey(button), findsNothing);
  });

  testWidgets('adds one after the password, and removes it', (tester) async {
    await open(tester, loggedIn: true);
    await tap(tester, find.text('Settings').first);
    expect(find.byType(PasskeyPanel), findsOneWidget);
    await tap(tester, find.byKey(const Key('passkey.add')));
    await tester.enterText(find.byKey(const Key('passkey.name')), 'Laptop');
    await tester.enterText(find.byKey(const Key('passkey.password')), 'wrong');
    await tap(tester, find.byKey(const Key('passkey.submit')));
    expect(device.options, isNull);
    await tester.enterText(find.byKey(const Key('passkey.password')), 'right');
    await tap(tester, find.byKey(const Key('passkey.submit')));
    expect(find.text('Laptop'), findsOneWidget);

    await tap(tester, find.byTooltip('Remove'));
    await tap(tester, find.byKey(const Key('passkey.remove.confirm')));
    expect(find.text('Laptop'), findsNothing);
  });
}
