import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/api/api_client.dart';
import 'package:mailmux/core/desktop/desktop_app.dart';
import 'package:mailmux/core/desktop/desktop_app_io.dart';
import 'package:mailmux/core/providers.dart';
import 'package:mailmux/core/push/device_push.dart';
import 'package:mailmux/core/push/mail_notices.dart';
import 'package:mailmux/core/push/push_messages.dart';
import 'package:mailmux/core/sse/sse_client.dart';
import 'package:mailmux/core/widgets/page_column.dart';
import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../helpers/fakes.dart';

class _FakeDesktop implements DesktopApp {
  final notices = <PushNotice>[];
  bool starts = false;
  int quits = 0;

  @override
  bool keepsRunning = false;

  @override
  Future<void> setKeepsRunning(bool on) async => keepsRunning = on;

  @override
  Future<bool> startsWithComputer() async => starts;

  @override
  Future<void> setStartsWithComputer(bool on) async => starts = on;

  @override
  Future<void> show() async {}

  @override
  Future<void> quit() async => quits++;

  @override
  Future<void> notify(PushNotice notice) async => notices.add(notice);

  final mails = FakeTray();

  @override
  NoticeTray mail(MailmuxApi api) => mails;
}

void main() {
  http.Response route(http.Request req) => switch (req.url.path) {
    '/api/v1/setup' => jsonResponse({'needs_setup': false}),
    '/api/v1/auth/me' => jsonResponse(meJson()),
    '/api/v1/accounts' => jsonResponse([accountJson()]),
    '/api/v1/push/test' => jsonResponse({'delivered': 0, 'failed': 0}),
    '/api/v1/threads' ||
    '/api/v1/mailboxes' ||
    '/api/v1/push/subscriptions' => jsonResponse([]),
    _ => jsonResponse({'error': 'not found'}, 404),
  };
  const stored = {
    'server_url': 'https://mail.example.com',
    'session_token': 't',
  };

  testWidgets('notifies, but not of new mail in a window that is in use', (
    tester,
  ) async {
    final sse = SilentSse();
    final desktop = _FakeDesktop();
    final push = FakeDevicePush(enabled: true);
    await pumpApp(
      tester,
      handler: route,
      sse: sse,
      stored: stored,
      desktop: desktop,
      overrides: [devicePushProvider.overrideWithValue(push)],
    );
    Future<void> notice(String json) async {
      sse.controllers.last.add(SseMessage('{"type":"notice","notice":$json}'));
      await settle(tester);
    }

    void window(AppLifecycleState s) =>
        tester.binding.handleAppLifecycleStateChanged(s);
    addTearDown(() => window(AppLifecycleState.resumed));

    window(AppLifecycleState.resumed);
    await notice('{"type":"new_mail","count":2}');
    expect(desktop.notices, isEmpty);
    await notice('{"type":"not_sent"}');
    expect(desktop.notices.single.body, 'A message was not sent');

    window(AppLifecycleState.inactive);
    await notice('{"type":"new_mail","count":2}');
    expect(desktop.notices.last.body, '2 new messages');
    await notice('{"type":"from_the_future"}');
    push.enabled = false;
    await notice('{"type":"new_mail","count":3}');
    expect(desktop.notices, hasLength(2));
  });

  testWidgets('says whom new mail is from, unless told not to', (tester) async {
    final sse = SilentSse();
    final desktop = _FakeDesktop();
    final list = <Object>[];
    void came(String id) => list.insert(0, {
      'message_id': 'm$id',
      'thread_id': 't$id',
      'account_id': accountId,
      'from_addr': '$id@x.example',
      'subject': 'About $id',
    });
    came('old');
    await pumpApp(
      tester,
      handler: (req) =>
          req.url.path == '/api/v1/push/mail' ? jsonResponse(list) : route(req),
      sse: sse,
      stored: stored,
      desktop: desktop,
      overrides: [
        devicePushProvider.overrideWithValue(FakeDevicePush(enabled: true)),
      ],
    );
    Future<void> push(int count) async {
      sse.controllers.last.add(
        SseMessage(
          '{"type":"notice","notice":{"type":"new_mail","count":$count}}',
        ),
      );
      await settle(tester);
    }

    void window(AppLifecycleState s) =>
        tester.binding.handleAppLifecycleStateChanged(s);
    addTearDown(() => window(AppLifecycleState.resumed));
    window(AppLifecycleState.resumed);
    sse.controllers.last.add(const SseOpen());
    await settle(tester);

    // Seen in the window: not news later.
    came('seen');
    await push(1);
    window(AppLifecycleState.inactive);
    came('a');
    came('b');
    await push(2);
    expect(desktop.mails.log, [
      'a@x.example: About a',
      'b@x.example: About b !',
    ]);

    // Too many to show each.
    for (final id in ['c', 'd', 'e', 'f']) {
      came(id);
    }
    await push(4);
    expect(desktop.mails.log, hasLength(2));
    expect(desktop.notices.single.body, '4 new messages');

    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(noticeDetailsKey, false);
    came('g');
    await push(1);
    expect(desktop.mails.log, hasLength(2));
    expect(desktop.notices.last.body, '1 new message');
  });

  testWidgets('settings: run without the window, start with the computer', (
    tester,
  ) async {
    final desktop = _FakeDesktop();
    await pumpApp(
      tester,
      handler: route,
      stored: stored,
      size: const Size(1400, 4000),
      desktop: desktop,
      overrides: [
        devicePushProvider.overrideWithValue(FakeDevicePush(enabled: true)),
      ],
    );
    Future<void> tap(Finder f) async {
      await tester.ensureVisible(f);
      await settle(tester);
      await tester.tap(f);
      await settle(tester);
    }

    await openSettingsPage(tester, 'notifications');
    final quit = find.byKey(const Key('desktop.quit'));
    expect(quit, findsNothing);
    await tap(find.byKey(const Key('desktop.keepRunning')));
    expect(desktop.keepsRunning, isTrue);
    await tap(find.byKey(const Key('desktop.autostart')));
    expect(desktop.starts, isTrue);
    await tap(quit);
    expect(desktop.quits, 1);
    await tap(find.byKey(const Key('push.test')));
    expect(find.text('Test sent: 1 delivered, 0 failed'), findsOneWidget);
  });

  test('the autostart entry', () async {
    final dir = await Directory.systemTemp.createTemp('autostart');
    addTearDown(() => dir.delete(recursive: true));
    final a = Autostart(
      environment: {
        'XDG_CONFIG_HOME': dir.path,
        'APPIMAGE': '/home/a b/Mail 100%.AppImage',
      },
    );
    expect(await a.isOn(), isFalse);
    await a.set(true);
    expect(await a.isOn(), isTrue);
    final entry = File(
      '${dir.path}/autostart/io.github.lucacraft89.mailmux.desktop',
    );
    expect(
      await entry.readAsString(),
      contains('Exec="/home/a b/Mail 100%%.AppImage" --background\n'),
    );
    await a.set(false);
    expect(await a.isOn(), isFalse);
    expect(desktopQuote(r'/a$b"c\d'), r'"/a\\$b\\"c\\\\d"');
  }, skip: !Platform.isLinux);

  testWidgets('a page scrolls from beside its column, where taps do nothing', (
    tester,
  ) async {
    final scroll = ScrollController();
    var taps = 0;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: PageColumn(
            maxWidth: 400,
            child: ListView.builder(
              controller: scroll,
              itemCount: 100,
              itemBuilder: (_, i) =>
                  ListTile(title: Text('$i'), onTap: () => taps++),
            ),
          ),
        ),
      ),
    );
    expect(tester.getRect(find.byType(ListView)).left, 200);
    for (final x in [20.0, 780.0, 400.0]) {
      final before = scroll.offset;
      final mouse = TestPointer(1, PointerDeviceKind.mouse)
        ..hover(Offset(x, 300));
      await tester.sendEventToBinding(mouse.scroll(const Offset(0, 50)));
      await tester.pump();
      expect(scroll.offset, before + 50, reason: 'at $x');
    }
    await tester.tapAt(const Offset(20, 300));
    expect(taps, 0);
    await tester.tapAt(const Offset(400, 300));
    expect(taps, 1);
  });
}
