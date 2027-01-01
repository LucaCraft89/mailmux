import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/providers.dart';
import 'package:mailmux/core/push/device_push.dart';
import 'package:mailmux/core/sse/sse_client.dart';
import 'package:mailmux/features/compose/compose_screen.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  Map<String, String> loggedIn() => {
    'server_url': 'https://mail.example.com',
    'session_token': 'tok',
  };

  http.Response? common(http.Request req) => switch (req.url.path) {
    '/api/v1/setup' => jsonResponse({'needs_setup': false}),
    '/api/v1/auth/me' => jsonResponse(meJson()),
    '/api/v1/accounts' => jsonResponse([accountJson()]),
    '/api/v1/auth/sessions' => jsonResponse([]),
    _ => null,
  };

  testWidgets('a draft of another program is gone on with', (tester) async {
    final requests = <http.Request>[];
    final row = {
      'id': 'm1',
      'account_id': accountId,
      'thread_id': 't1',
      'subject': 'Hike',
      'from_addr': 'me@example.com',
      'to_addrs': ['nia@example.org'],
      'is_seen': true,
      'is_draft': true,
      'mailboxes': ['drafts:Drafts'],
    };
    final sse = SilentSse();
    await pumpApp(
      tester,
      stored: loggedIn(),
      sse: sse,
      size: const Size(1400, 1400),
      requests: requests,
      handler: (req) =>
          common(req) ??
          switch (req.url.path) {
            '/api/v1/threads' => jsonResponse([threadJson('t1', 'Hike')]),
            '/api/v1/threads/t1' => Future.delayed(
              const Duration(milliseconds: 200),
              () => jsonResponse([row]),
            ),
            '/api/v1/messages/m1' => jsonResponse({
              ...row,
              'text': 'The ridge?',
              'html': '<p>The <b>ridge</b>?</p><img src="data:,">',
              'attachments': [],
            }),
            '/api/v1/messages/m1/draft' => jsonResponse({
              ...draftJson(
                'd1',
                revision: 1,
                to: ['nia@example.org'],
                subject: 'Hike',
              ),
              'account_id': accountId,
              'text': 'The ridge?',
              'format': 'markdown',
              'source': 'The **ridge**?',
              'draft_of': 'm1',
            }),
            '/api/v1/drafts/d1' => jsonResponse({
              ...jsonDecode(req.body) as Map<String, dynamic>,
              'id': 'd1',
              'revision': 2,
            }),
            _ => jsonResponse({'error': 'not found'}, 404),
          },
    );
    await tester.tap(find.text('Hike').first);
    await settle(tester);
    expect(find.byKey(const Key('reply.m1')), findsNothing);
    // New mail somewhere: what is open stays as it is.
    final button = find.byKey(const Key('continueDraft.m1'));
    final before = tester.element(button);
    sse.controllers.last.add(
      const SseMessage('{"type":"changed","seq_hint":99}'),
    );
    for (var i = 0; i < 30; i++) {
      await tester.pump(const Duration(milliseconds: 50));
      expect(tester.element(button), same(before));
    }
    expect(
      requests.where((r) => r.url.path == '/api/v1/threads/t1').length,
      greaterThan(1),
    );
    await tester.tap(find.byKey(const Key('continueDraft.m1')));
    await settle(tester, 20);
    expect(find.byType(ComposeScreen), findsOneWidget);
    expect(find.textContaining('are not kept'), findsOneWidget);
    await tester.enterText(
      find.byKey(const Key('compose.subject')),
      'Hike on Saturday',
    );
    await settle(tester, 100);
    final saved = jsonDecode(
      requests.lastWhere((r) => r.url.path == '/api/v1/drafts/d1').body,
    );
    expect(saved, containsPair('draft_of', 'm1'));
    expect(saved, containsPair('source', 'The **ridge**?'));
    expect(saved, containsPair('subject', 'Hike on Saturday'));
  });

  testWidgets('Drafts folder lists Mailmux drafts above provider drafts', (
    tester,
  ) async {
    final sse = SilentSse();
    var drafts = [
      draftJson('d1', revision: 3, to: ['bob@example.org'], subject: 'Plan'),
    ];
    await pumpApp(
      tester,
      stored: loggedIn(),
      sse: sse,
      handler: (req) {
        final c = common(req);
        if (c != null) return c;
        return switch (req.url.path) {
          '/api/v1/drafts' => jsonResponse(drafts),
          '/api/v1/threads' =>
            req.url.queryParameters['role'] == 'drafts'
                ? jsonResponse([threadJson('t1', 'Provider draft')])
                : jsonResponse([threadJson('t0', 'Inbox mail')]),
          _ => jsonResponse({'error': 'not found'}, 404),
        };
      },
    );
    expect(find.text('Mailmux drafts'), findsNothing);

    await tester.tap(find.text('Drafts').first);
    await settle(tester);
    expect(find.text('Mailmux drafts'), findsOneWidget);
    expect(find.text('From your accounts'), findsOneWidget);
    expect(find.byKey(const Key('draft.d1')), findsOneWidget);
    expect(find.text('Provider draft'), findsOneWidget);
    expect(
      tester.getTopLeft(find.byKey(const Key('draft.d1'))).dy,
      lessThan(tester.getTopLeft(find.text('Provider draft')).dy),
    );

    // A live `changed` event refetches the drafts.
    drafts = [
      ...drafts,
      draftJson('d2', subject: 'Second', to: ['carol@example.org']),
    ];
    sse.controllers.last.add(const SseMessage('{"type":"changed"}'));
    await settle(tester);
    expect(find.byKey(const Key('draft.d2')), findsOneWidget);

    await tester.tap(find.byKey(const Key('draft.d1')));
    await settle(tester);
    final screen = tester.widget<ComposeScreen>(find.byType(ComposeScreen));
    expect(screen.draft.draftId, 'd1');
    expect(screen.draft.revision, 3);
    expect(find.byKey(const Key('chip.bob@example.org')), findsOneWidget);
    expect(find.text('Plan'), findsWidgets);
  });

  group('settings notifications', () {
    late List<http.Request> reqs;
    late List<Map<String, dynamic>> devices;

    http.Response handler(http.Request req) {
      final c = common(req);
      if (c != null) return c;
      final p = req.url.path;
      if (p == '/api/v1/push/subscriptions') return jsonResponse(devices);
      if (p == '/api/v1/push/test') {
        return jsonResponse({'delivered': 1, 'failed': 0});
      }
      if (p.startsWith('/api/v1/push/subscriptions/') &&
          req.method == 'DELETE') {
        devices = [];
        return jsonResponse({'ok': true});
      }
      if (p == '/api/v1/threads') return jsonResponse([]);
      return jsonResponse({'error': 'not found'}, 404);
    }

    Future<void> openSettings(
      WidgetTester tester,
      DevicePush push, {
      Map<String, Object> prefs = const {},
    }) async {
      reqs = [];
      devices = [
        {
          'id': 's1',
          'kind': 'webpush',
          'device_name': 'Firefox on Linux',
          'created_at': '2026-12-18T09:00:00Z',
          'last_success_at': null,
          'failures': 0,
        },
      ];
      await pumpApp(
        tester,
        stored: loggedIn(),
        requests: reqs,
        handler: handler,
        size: const Size(1400, 4000),
        initialPrefs: prefs,
        overrides: [devicePushProvider.overrideWithValue(push)],
      );
      await openSettingsPage(tester, 'notifications');
    }

    testWidgets('toggle, test, device list and remove', (tester) async {
      final push = FakeDevicePush();
      await openSettings(tester, push);
      expect(find.text('Notifications on this device'), findsOneWidget);
      expect(find.text('Firefox on Linux'), findsOneWidget);
      expect(find.text('Nothing delivered yet'), findsOneWidget);

      await tester.ensureVisible(find.byKey(const Key('push.toggle')));
      await settle(tester);
      await tester.tap(find.byKey(const Key('push.toggle')));
      await settle(tester);
      expect(push.enableCalls, 1);
      expect(
        tester
            .widget<SwitchListTile>(find.byKey(const Key('push.toggle')))
            .value,
        isTrue,
      );

      await tester.ensureVisible(find.byKey(const Key('push.test')));
      await settle(tester);
      await tester.tap(find.byKey(const Key('push.test')));
      await settle(tester);
      expect(find.text('Test sent: 1 delivered, 0 failed'), findsOneWidget);

      await tester.ensureVisible(find.byKey(const Key('push.remove.s1')));
      await settle(tester);
      await tester.tap(find.byKey(const Key('push.remove.s1')));
      await settle(tester);
      expect(
        reqs.any(
          (r) =>
              r.method == 'DELETE' &&
              r.url.path == '/api/v1/push/subscriptions/s1',
        ),
        isTrue,
      );
      expect(
        find.text('No devices receive notifications yet.'),
        findsOneWidget,
      );

      await tester.tap(find.byKey(const Key('push.toggle')));
      await settle(tester);
      expect(push.disableCalls, 1);
    });

    testWidgets('registers again for the same user, stops for another', (
      tester,
    ) async {
      final push = FakeDevicePush(enabled: true);
      await openSettings(tester, push);
      expect(push.enableCalls, 1);

      await tester.pumpWidget(const SizedBox());
      await openSettings(tester, push, prefs: {'push_user': 'someone else'});
      expect(push.enableCalls, 1);
      expect(push.disableCalls, 1);
    });

    testWidgets('with several apps to deliver them, asks which', (
      tester,
    ) async {
      final push = FakeDevicePush(
        apps: const [
          PushApp('io.heckel.ntfy', 'ntfy'),
          PushApp('org.example.push', 'org.example.push'),
        ],
      );
      await openSettings(tester, push);
      final toggle = find.byKey(const Key('push.toggle'));
      await tester.ensureVisible(toggle);
      await settle(tester);
      await tester.tap(toggle);
      await settle(tester);
      await tester.tapAt(const Offset(5, 5));
      await settle(tester);
      expect(push.enabled, isFalse);
      await tester.tap(toggle);
      await settle(tester);
      await tester.tap(find.byKey(const Key('push.app.org.example.push')));
      await settle(tester);
      expect(push.picked!.id, 'org.example.push');
      expect(tester.widget<SwitchListTile>(toggle).value, isTrue);
    });

    testWidgets('says who delivers, and what holds them up', (tester) async {
      final push = _Ways();
      await openSettings(tester, push);
      final toggle = find.byKey(const Key('push.toggle'));
      await tester.ensureVisible(toggle);
      await settle(tester);
      await tester.tap(toggle);
      await settle(tester);
      // Asked at once, since they would be late.
      expect(push.asked, 1);
      expect(find.text('Delivered by Mailmux'), findsOneWidget);
      expect(find.byKey(const Key('push.unrestricted')), findsOneWidget);
      expect(find.byKey(const Key('push.way.change')), findsNothing);
      await tester.ensureVisible(find.byKey(const Key('push.autostart')));
      await settle(tester);
      await tester.tap(find.byKey(const Key('push.autostart')));
      expect(push.autostarts, 1);

      // Back from the settings of the phone, where ntfy came as well.
      push
        ..others = true
        ..now = const PushWay();
      tester.binding
        ..handleAppLifecycleStateChanged(AppLifecycleState.inactive)
        ..handleAppLifecycleStateChanged(AppLifecycleState.resumed);
      await settle(tester);
      expect(find.byKey(const Key('push.unrestricted')), findsNothing);
      await tester.ensureVisible(find.byKey(const Key('push.way.change')));
      await settle(tester);
      await tester.tap(find.byKey(const Key('push.way.change')));
      await settle(tester);
      expect(push.enableCalls, 2);
    });

    testWidgets('permission denied is explained', (tester) async {
      final push = FakeDevicePush(
        failWith: const PushSetupException(PushFailure.permissionDenied),
      );
      await openSettings(tester, push);
      await tester.ensureVisible(find.byKey(const Key('push.toggle')));
      await settle(tester);
      await tester.tap(find.byKey(const Key('push.toggle')));
      await settle(tester);
      expect(find.textContaining('Notifications are blocked'), findsOneWidget);
      expect(
        tester
            .widget<SwitchListTile>(find.byKey(const Key('push.toggle')))
            .value,
        isFalse,
      );
    });

    testWidgets('unsupported platforms explain live updates', (tester) async {
      await openSettings(tester, const UnsupportedDevicePush());
      expect(find.byKey(const Key('push.toggle')), findsNothing);
      expect(
        find.text(
          'Not available on this device. Mailmux updates live while it is open.',
        ),
        findsOneWidget,
      );
    });
  });
}

class _Ways extends FakeDevicePush implements PushWays {
  PushWay now = const PushWay(restricted: true, autostart: true);
  bool others = false;
  int asked = 0;
  int autostarts = 0;

  @override
  Future<PushWay> way() async => now;

  @override
  Future<bool> otherApps() async => others;

  @override
  Future<void> askUnrestricted() async => asked++;

  @override
  Future<void> openAutostart() async => autostarts++;
}
