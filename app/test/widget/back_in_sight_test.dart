import 'dart:async';
import 'dart:io';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:mailmux/core/activity.dart';
import 'package:mailmux/core/api/api_client.dart';
import 'package:mailmux/core/api/api_error.dart';
import 'package:mailmux/core/net/client_io.dart';
import 'package:mailmux/core/sse/sse_client.dart';
import 'package:mailmux/features/auth/unreachable_screen.dart';
import 'package:mailmux/features/live/live_events.dart';
import 'package:mailmux/features/shell/home_shell.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

const signedIn = {
  'server_url': 'https://mail.x.example',
  'session_token': 't0ken',
};

http.Response answer(http.Request r) => switch (r.url.path) {
  '/api/v1/setup' => jsonResponse({'needs_setup': false}),
  '/api/v1/auth/me' => jsonResponse(meJson()),
  '/api/v1/accounts' => jsonResponse([accountJson()]),
  '/api/v1/threads' => jsonResponse([threadJson('t1', 'Hello')]),
  '/readyz' => http.Response('ok', 200),
  '/api/v1/mailboxes' => jsonResponse([]),
  _ => jsonResponse({'error': 'not found'}, 404),
};

void life(WidgetTester tester, List<AppLifecycleState> states) =>
    states.forEach(tester.binding.handleAppLifecycleStateChanged);

const away = [
  AppLifecycleState.inactive,
  AppLifecycleState.hidden,
  AppLifecycleState.paused,
];
const back = [
  AppLifecycleState.hidden,
  AppLifecycleState.inactive,
  AppLifecycleState.resumed,
];

void main() {
  testWidgets('loading says what it waits for, and since when', (tester) async {
    final never = Completer<http.Response>();
    await pumpApp(
      tester,
      stored: signedIn,
      handler: (r) => r.url.path == '/api/v1/setup' ? never.future : answer(r),
    );
    await tester.pump(const Duration(seconds: 1));
    expect(find.text('Connecting to mail.x.example'), findsOneWidget);
    expect(find.textContaining('GET /setup'), findsNothing);
    await tester.pump(const Duration(seconds: 1));
    await tester.pump(const Duration(seconds: 1));
    await tester.pump(const Duration(seconds: 1));
    expect(find.textContaining('GET /setup · no answer yet'), findsOneWidget);
    never.complete(jsonResponse({'needs_setup': false}));
    await settle(tester);
    expect(find.byType(HomeShell), findsOneWidget);
  });

  testWidgets('the start goes on trying by itself', (tester) async {
    var up = false;
    await pumpApp(
      tester,
      stored: signedIn,
      handler: (r) =>
          up ? answer(r) : throw const SocketException('No route to host'),
    );
    expect(find.byType(UnreachableScreen), findsOneWidget);
    await tester.pump(const Duration(seconds: 3));
    await settle(tester, 2);
    expect(find.byType(UnreachableScreen), findsOneWidget);
    up = true;
    await tester.pump(const Duration(seconds: 5));
    await settle(tester);
    expect(find.byType(HomeShell), findsOneWidget);
  });

  testWidgets('back in sight the start tries at once', (tester) async {
    var up = false;
    await pumpApp(
      tester,
      stored: signedIn,
      handler: (r) =>
          up ? answer(r) : throw const SocketException('No route to host'),
    );
    life(tester, away);
    up = true;
    life(tester, back);
    await settle(tester);
    expect(find.byType(HomeShell), findsOneWidget);
  });

  testWidgets('back in sight it reconnects at once and loads what failed', (
    tester,
  ) async {
    var up = true;
    final sse = SilentSse();
    final loads = <bool>[];
    final page = FutureProvider((ref) async {
      loads.add(up);
      if (!up) throw const NetworkException('gone');
      return 'loaded';
    });
    await pumpApp(tester, stored: signedIn, sse: sse, handler: answer);
    sse.controllers.last.add(const SseOpen());
    await settle(tester);
    final c = ProviderScope.containerOf(tester.element(find.byType(HomeShell)));
    LiveState live() => c.read(liveEventsProvider);
    expect(live().connected, true);

    // Cut off in the background, more than once.
    life(tester, away);
    up = false;
    c.listen(page, (_, _) {});
    await settle(tester, 2);
    expect(c.read(page).hasError, true);
    await sse.controllers.last.close();
    await settle(tester, 2);
    expect(live().connected, false);
    final before = sse.controllers.length;

    up = true;
    life(tester, back);
    expect(sse.controllers.length, before + 1);
    expect(live().unreachable, false);
    sse.controllers.last.add(const SseOpen());
    await settle(tester);
    expect(live().connected, true);
    expect(c.read(page).value, 'loaded');
    expect(loads, [false, true]);
    // The retry that was waiting does not connect a second time.
    await tester.pump(const Duration(seconds: 12));
    expect(sse.controllers.length, before + 1);
  });

  testWidgets('a connection that fell silent meanwhile is replaced', (
    tester,
  ) async {
    var time = DateTime(2026);
    LiveEventsController.now = () => time;
    addTearDown(() => LiveEventsController.now = DateTime.now);
    final sse = SilentSse();
    await pumpApp(tester, stored: signedIn, sse: sse, handler: answer);
    sse.controllers.last
      ..add(const SseOpen())
      ..add(const SseHeartbeat());
    await settle(tester);
    final n = sse.controllers.length;
    life(tester, away);
    time = time.add(const Duration(seconds: 12));
    life(tester, back);
    expect(sse.controllers.length, n, reason: 'still fresh');
    life(tester, away);
    time = time.add(const Duration(minutes: 5));
    life(tester, back);
    expect(sse.controllers.length, n + 1);
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('an answer that stops in the middle is given up', (tester) async {
    final body = StreamController<List<int>>();
    final api = MailmuxApi(
      server: Uri.parse('https://mail.x.example'),
      client: MockClient.streaming(
        (_, _) async => http.StreamedResponse(body.stream, 200),
      ),
    );
    Object? error;
    unawaited(
      api.needsSetup().then<void>((_) {}, onError: (Object e) => error = e),
    );
    await tester.pump(const Duration(seconds: 20));
    body.add([123]);
    await tester.pump(const Duration(seconds: 20));
    expect(doings.single.received, 1);
    expect(error, isNull);
    await tester.pump(const Duration(seconds: 11));
    expect(error, isA<NetworkException>());
    expect(doings, isEmpty);
  });

  test('new connections do not break off what is under way', () async {
    await HttpOverrides.runZoned(() async {
      final go = Completer<void>();
      final ports = <int>{};
      final server = await HttpServer.bind('127.0.0.1', 0);
      server.listen((r) async {
        ports.add(r.connectionInfo!.remotePort);
        if (r.uri.path == '/slow') await go.future;
        r.response.write('ok');
        await r.response.close();
      });
      final client = IoRenewableClient();
      Uri to(String p) => Uri.parse('http://127.0.0.1:${server.port}$p');
      final slow = client.get(to('/slow'));
      await client.get(to('/a'));
      final used = ports.length;
      client.renew();
      await client.get(to('/b'));
      expect(ports.length, greaterThan(used));
      go.complete();
      expect((await slow).body, 'ok');
      client.close();
      await server.close(force: true);
    }, createHttpClient: (c) => _Real().createHttpClient(c));
  });
}

class _Real extends HttpOverrides {}
