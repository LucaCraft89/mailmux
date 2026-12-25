import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:crypto/crypto.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/browser_login/browser_login.dart';
import 'package:mailmux/core/browser_login/browser_login_io.dart';
import 'package:mailmux/features/auth/login_screen.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

class FakeBrowser implements BrowserLogin {
  Uri? page;
  Completer<String?>? _waiting;
  ({String code, String state})? left;

  @override
  bool get supported => true;
  @override
  Future<String?> ask(
    Uri Function(String to) page, {
    required String state,
    required DonePage done,
  }) {
    this.page = page('app');
    return (_waiting = Completer()).future;
  }

  void answer(String code) => _waiting!.complete(code);
  @override
  void cancel() => _waiting?.complete(null);
  @override
  Future<({String code, String state})?> takeReturn() async => left;
}

class FakeRequest implements AppRequestLink {
  FakeRequest(this.pending);
  @override
  AppRequest? pending;
  final left = <Uri>[];
  @override
  void done() => pending = null;
  @override
  void leave(Uri to) => left.add(to);
}

void main() {
  final challenge = 'c' * 43;
  late List<http.Request> requests;
  late bool known;
  late int finish;

  setUp(() {
    requests = [];
    known = true;
    finish = 200;
  });

  http.Response handler(http.Request r) =>
      switch (r.url.path.replaceFirst('/api/v1', '')) {
        '/setup' => jsonResponse({
          'needs_setup': false,
          if (known) 'app_login': true,
        }),
        '/auth/me' => jsonResponse(meJson()),
        '/auth/app' => jsonResponse({'code': 'the-code'}),
        '/auth/app/finish' => jsonResponse(
          finish == 200 ? {'token': 'tok', 'user': meJson()} : {'error': 'x'},
          finish,
        ),
        _ => jsonResponse(<Object>[]),
      };

  Map<String, dynamic> sent(String path) =>
      jsonDecode(requests.singleWhere((r) => r.url.path.endsWith(path)).body)
          as Map<String, dynamic>;

  Future<void> press(WidgetTester tester, String key) async {
    final f = find.byKey(Key(key));
    await tester.ensureVisible(f);
    await tester.tap(f);
    await settle(tester);
  }

  group('in the app', () {
    testWidgets('from the first screen to the inbox', (tester) async {
      final b = FakeBrowser();
      await pumpApp(
        tester,
        handler: handler,
        requests: requests,
        overrides: [browserLoginProvider.overrideWithValue(b)],
      );
      await settle(tester);
      await press(tester, 'login.browser');
      expect(b.page, isNull, reason: 'no address yet');
      await tester.enterText(
        find.byKey(const Key('login.server')),
        'mail.example.com',
      );
      await press(tester, 'login.browser');
      expect(b.page!.origin, 'https://mail.example.com');
      expect(b.page!.fragment, startsWith('app?'));
      final asked = AppRequest.parse(b.page!.fragment.substring(4))!;
      expect(asked.device, startsWith('Mailmux on '));
      expect(find.byKey(const Key('login.browser.cancel')), findsOneWidget);
      b.answer('the-code');
      await settle(tester);
      expect(find.byType(LoginScreen), findsNothing);
      final body = sent('/auth/app/finish');
      expect(body['code'], 'the-code');
      final hash = sha256.convert(ascii.encode(body['verifier'] as String));
      expect(asked.challenge, base64Url.encode(hash.bytes).replaceAll('=', ''));
    });

    Future<FakeBrowser> loggedOut(
      WidgetTester tester, {
      ({String code, String state})? left,
      String? kept,
    }) async {
      final b = FakeBrowser()..left = left;
      await pumpApp(
        tester,
        handler: handler,
        requests: requests,
        stored: {
          'server_url': 'https://mail.example.com',
          'browser_login': ?kept,
        },
        overrides: [browserLoginProvider.overrideWithValue(b)],
      );
      await settle(tester);
      return b;
    }

    testWidgets('called off, too late, and an old server', (tester) async {
      final b = await loggedOut(tester);
      await press(tester, 'login.browser');
      await press(tester, 'login.browser.cancel');
      expect(find.byKey(const Key('login.error')), findsNothing);
      finish = 401;
      await press(tester, 'login.browser');
      b.answer('old');
      await settle(tester);
      expect(find.textContaining('took too long'), findsOneWidget);
      known = false;
      await press(tester, 'login.browser');
      expect(find.textContaining('too old'), findsOneWidget);
    });

    testWidgets('goes on after Android ended the app', (tester) async {
      await loggedOut(tester, left: (code: 'c', state: 's'), kept: 's secret');
      expect(find.byType(LoginScreen), findsNothing);
      expect(sent('/auth/app/finish'), {'code': 'c', 'verifier': 'secret'});
    });

    testWidgets('takes no code it did not ask for', (tester) async {
      await loggedOut(
        tester,
        left: (code: 'c', state: 'other'),
        kept: 's secret',
      );
      expect(find.byType(LoginScreen), findsOneWidget);
      expect(requests.where((r) => r.url.path.contains('/app/')), isEmpty);
    });
  });

  group('in the browser', () {
    Future<FakeRequest> open(
      WidgetTester tester, {
      required String to,
      bool loggedIn = true,
    }) async {
      final link = FakeRequest(
        AppRequest(challenge: challenge, state: 's', to: to, device: 'Phone'),
      );
      await pumpApp(
        tester,
        handler: handler,
        requests: requests,
        stored: {
          'server_url': 'https://mail.example.com',
          if (loggedIn) 'session_token': 't',
        },
        overrides: [appRequestProvider.overrideWithValue(link)],
      );
      await settle(tester);
      return link;
    }

    testWidgets('lets the app in', (tester) async {
      final link = await open(tester, to: 'app');
      expect(find.text('Phone'), findsOneWidget);
      expect(link.left, isEmpty);
      await press(tester, 'appRequest.allow');
      expect(sent('/auth/app'), {
        'challenge': challenge,
        'device_name': 'Phone',
      });
      final to = Uri.parse(
        'io.github.lucacraft89.mailmux://signed-in?code=the-code&state=s',
      );
      expect(link.left, [to]);
      expect(link.pending, isNull);
      // The browser did not open the app: press for it.
      await press(tester, 'appRequest.allow');
      expect(link.left, [to, to]);
    });

    testWidgets('cancelling lets nobody in', (tester) async {
      final link = await open(tester, to: '4000');
      await press(tester, 'appRequest.cancel');
      expect(link.left, isEmpty);
      expect(link.pending, isNull);
      expect(requests.where((r) => r.url.path.endsWith('/auth/app')), isEmpty);
    });

    testWidgets('waits for the sign-in', (tester) async {
      final link = await open(tester, to: 'app', loggedIn: false);
      expect(find.text('Sign in to continue in the app'), findsOneWidget);
      expect(link.pending, isNotNull);
    });
  });

  test('the way back leads only to this device', () {
    AppRequest? parse(String to) => AppRequest.parse(
      Uri(
        queryParameters: {
          'challenge': challenge,
          'state': 's',
          'to': to,
          'device': 'x',
        },
      ).query,
    );
    expect(
      parse('4000')!.back('c&d').toString(),
      'http://127.0.0.1:4000/?code=c%26d&state=s',
    );
    for (final to in [
      '80',
      '70000',
      '4000@evil.example',
      'evil.example',
      'https://evil.example',
      '',
    ]) {
      expect(parse(to), isNull, reason: to);
    }
    expect(AppRequest.parse('to=app&state=s&challenge=short'), isNull);
    expect(AppRequest.parse('%zz'), isNull);
  });

  test('on a computer, a port waits for the right answer', () async {
    final opened = Completer<Uri>();
    final b = DesktopBrowserLogin(open: (p) async => opened.complete(p));
    final code = b.ask(
      (to) => Uri.parse('http://127.0.0.1:$to/'),
      state: 's',
      done: (title: 'Done <b>', text: 'Bye'),
    );
    final at = await opened.future;
    Future<(int, String)> get(String q) => HttpOverrides.runZoned(() async {
      final c = HttpClient();
      final r = await (await c.getUrl(at.replace(query: q))).close();
      final body = await utf8.decodeStream(r);
      c.close();
      return (r.statusCode, body);
    }, createHttpClient: (_) => _RealOverrides().createHttpClient(null));
    expect((await get('code=bad&state=x')).$1, 404);
    final (status, body) = await get('code=good&state=s');
    expect(status, 200);
    expect(body, contains('Done &lt;b&gt;'));
    expect(await code, 'good');
    await expectLater(
      get('code=good&state=s'),
      throwsA(isA<SocketException>()),
    );
  });

  testWidgets('on Android, the way back comes with the app', (tester) async {
    const channel = MethodChannel('mailmux/sign_in');
    String? address;
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(channel, (
      _,
    ) async {
      final a = address;
      address = null;
      return a;
    });
    final b = AndroidBrowserLogin(open: (_) async {});
    String? code;
    unawaited(
      b
          .ask((_) => Uri(), state: 's', done: (title: '', text: ''))
          .then((c) => code = c),
    );
    await tester.pump();
    void leaveAndReturn() {
      for (final s in [
        AppLifecycleState.inactive,
        AppLifecycleState.hidden,
        AppLifecycleState.paused,
        AppLifecycleState.hidden,
        AppLifecycleState.inactive,
        AppLifecycleState.resumed,
      ]) {
        tester.binding.handleAppLifecycleStateChanged(s);
      }
    }

    leaveAndReturn();
    await tester.pump();
    expect(code, isNull);
    address = '${AppRequest.scheme}://signed-in?code=c&state=s';
    leaveAndReturn();
    await tester.pump();
    expect(code, 'c');
  });
}

class _RealOverrides extends HttpOverrides {}
