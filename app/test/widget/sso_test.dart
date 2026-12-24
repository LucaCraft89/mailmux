import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/api/json.dart';
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/core/sso/sso.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

class FakeBrowser implements SsoBrowser {
  FakeBrowser([this._back]);
  SsoReturn? _back;
  (String, bool)? left;

  @override
  bool get supported => true;
  @override
  void leave(SsoStart start, {required bool link}) => left = (start.url, link);
  @override
  SsoReturn? takeReturn() {
    final b = _back;
    _back = null;
    return b;
  }
}

SsoReturn back({required bool link}) =>
    SsoReturn(state: 's', code: 'c', key: 'k', link: link);

void main() {
  late List<http.Request> requests;
  late String? provider;
  late Map<String, dynamic>? link;
  late (Object, int) finish;

  setUp(() {
    requests = [];
    provider = 'Authentik';
    link = null;
    finish = ({'token': 'tok', 'user': meJson()}, 200);
  });

  http.Response handler(http.Request r) {
    final path = r.url.path.replaceFirst('/api/v1', '');
    switch ((r.method, path)) {
      case (_, '/setup'):
        return jsonResponse({'needs_setup': false, 'sso': provider});
      case (_, '/auth/me'):
        return jsonResponse(meJson());
      case (_, '/auth/sso'):
        return jsonResponse({'name': provider, 'link': link});
      case ('POST', '/auth/sso/link'):
        if ((jsonDecode(r.body) as Json)['password'] == 'wrong') {
          return jsonResponse({'error': 'wrong_password'}, 400);
        }
        return jsonResponse({'url': 'https://id.example/l', 'key': 'k'});
      case ('DELETE', '/auth/sso/link'):
        link = null;
        return jsonResponse({'ok': true});
      case (_, '/auth/sso/login'):
        return jsonResponse({'url': 'https://id.example/a', 'key': 'k'});
      case (_, '/auth/sso/login/finish') || (_, '/auth/sso/link/finish'):
        return jsonResponse(finish.$1, finish.$2);
      default:
        return jsonResponse(<Object>[]);
    }
  }

  Future<void> open(
    WidgetTester tester,
    FakeBrowser browser, {
    bool loggedIn = false,
  }) => pumpApp(
    tester,
    handler: handler,
    requests: requests,
    size: const Size(1400, 3200),
    stored: {
      'server_url': 'https://mail.example.com',
      if (loggedIn) 'session_token': 'tok',
    },
    overrides: [ssoBrowserProvider.overrideWithValue(browser)],
  );

  Future<void> tap(WidgetTester tester, Finder f) async {
    await tester.ensureVisible(f);
    await tester.tap(f);
    await settle(tester);
  }

  const button = Key('login.sso');

  testWidgets('leaves for the provider', (tester) async {
    final b = FakeBrowser();
    await open(tester, b);
    expect(find.text('Sign in with Authentik'), findsOneWidget);
    await tap(tester, find.byKey(button));
    expect(b.left, ('https://id.example/a', false));
  });

  testWidgets('is hidden without a provider', (tester) async {
    provider = null;
    await open(tester, FakeBrowser());
    expect(find.byKey(const Key('login.submit')), findsOneWidget);
    expect(find.byKey(button), findsNothing);
  });

  testWidgets('comes back signed in', (tester) async {
    await open(tester, FakeBrowser(back(link: false)));
    final sent = requests.singleWhere(
      (r) => r.url.path.endsWith('/login/finish'),
    );
    expect(jsonDecode(sent.body), containsPair('key', 'k'));
    expect(find.byKey(const Key('login.email')), findsNothing);
  });

  testWidgets('says when the account is not linked', (tester) async {
    finish = ({'error': 'sso_unlinked'}, 400);
    await open(tester, FakeBrowser(back(link: false)));
    expect(
      find.textContaining("isn't linked to a Mailmux user"),
      findsOneWidget,
    );
    expect(find.byKey(const Key('login.email')), findsOneWidget);
  });

  testWidgets('links after the password, and unlinks', (tester) async {
    final b = FakeBrowser();
    await open(tester, b, loggedIn: true);
    await tap(tester, find.text('Settings').first);
    await tap(tester, find.byKey(const Key('sso.link')));
    await tester.enterText(find.byKey(const Key('sso.password')), 'wrong');
    await tap(tester, find.byKey(const Key('sso.submit')));
    expect(b.left, isNull);
    await tester.enterText(find.byKey(const Key('sso.password')), 'right');
    await tap(tester, find.byKey(const Key('sso.submit')));
    expect(b.left, ('https://id.example/l', true));
  });

  testWidgets('comes back linked, and unlinks', (tester) async {
    link = {'name': 'ann@id.example'};
    finish = ({'ok': true}, 200);
    await open(tester, FakeBrowser(back(link: true)), loggedIn: true);
    expect(find.text('Account linked'), findsOneWidget);
    await tap(tester, find.text('Settings').first);
    expect(find.text('ann@id.example'), findsOneWidget);
    await tap(tester, find.byKey(const Key('sso.unlink')));
    await tap(tester, find.byKey(const Key('sso.unlink.confirm')));
    expect(find.text('ann@id.example'), findsNothing);
    expect(find.byKey(const Key('sso.link')), findsOneWidget);
  });
}
