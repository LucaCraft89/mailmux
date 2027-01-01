import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/features/lock/app_lock.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  const channel = MethodChannel('mailmux/app_lock');
  final asked = <String>[];
  var answer = true;

  Future<void> start(WidgetTester tester, {int? after}) async {
    asked.clear();
    answer = true;
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(channel, (
      call,
    ) async {
      asked.add(call.method);
      return switch (call.method) {
        'secure' => true,
        'ask' => answer,
        _ => null,
      };
    });
    addTearDown(
      () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        channel,
        null,
      ),
    );
    await pumpApp(
      tester,
      handler: (r) => switch (r.url.path.replaceFirst('/api/v1', '')) {
        '/setup' => jsonResponse({'needs_setup': false}),
        '/auth/me' => jsonResponse(meJson()),
        '/accounts' => jsonResponse([accountJson()]),
        '/prefs' => jsonResponse({'revision': 0, 'doc': <String, Object>{}}),
        '/threads' => jsonResponse([threadJson('t1', 'Top secret')]),
        _ => jsonResponse(<Object>[]),
      },
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      initialPrefs: {'app_lock_minutes': ?after},
    );
    await settle(tester);
  }

  void away(WidgetTester tester) {
    for (final s in [
      AppLifecycleState.inactive,
      AppLifecycleState.hidden,
      AppLifecycleState.paused,
    ]) {
      tester.binding.handleAppLifecycleStateChanged(s);
    }
  }

  void back(WidgetTester tester) {
    for (final s in [
      AppLifecycleState.hidden,
      AppLifecycleState.inactive,
      AppLifecycleState.resumed,
    ]) {
      tester.binding.handleAppLifecycleStateChanged(s);
    }
  }

  final lock = find.byKey(const Key('appLock'));
  final mail = find.text('Top secret');

  testWidgets('asks when it starts, and again when left', (tester) async {
    await start(tester, after: 0);
    expect(asked, containsAllInOrder(['hide', 'secure', 'ask']));
    expect(lock, findsNothing);
    expect(mail, findsOneWidget);

    answer = false;
    away(tester);
    back(tester);
    await settle(tester);
    expect(lock, findsOneWidget);
    expect(mail, findsNothing);
    answer = true;
    await tester.tap(find.byKey(const Key('appLock.unlock')));
    await settle(tester);
    expect(lock, findsNothing);
    expect(mail, findsOneWidget);
  });

  testWidgets('a short look elsewhere does not lock', (tester) async {
    await start(tester, after: 5);
    asked.clear();
    away(tester);
    back(tester);
    await settle(tester);
    expect(lock, findsNothing);
    expect(asked, isNot(contains('ask')));
  });

  testWidgets('back does not go around it', (tester) async {
    await start(tester, after: 0);
    answer = false;
    away(tester);
    back(tester);
    await settle(tester);
    final popped = <String>[];
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (c) async {
        popped.add(c.method);
        return null;
      },
    );
    addTearDown(
      () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        SystemChannels.platform,
        null,
      ),
    );
    await tester.binding.handlePopRoute();
    expect(popped, contains('SystemNavigator.pop'));
    expect(lock, findsOneWidget);
  });

  testWidgets('off unless turned on, and then only once the phone agreed', (
    tester,
  ) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.android;
    await start(tester);
    expect(asked, isNot(contains('ask')));
    tester
        .state<NavigatorState>(find.byType(Navigator))
        .push(
          MaterialPageRoute<void>(
            builder: (_) => const Scaffold(body: AppLockSetting()),
          ),
        );
    await settle(tester);
    bool on() => tester
        .widget<SwitchListTile>(find.byKey(const Key('appLock.switch')))
        .value;
    answer = false;
    await tester.tap(find.byKey(const Key('appLock.switch')));
    await settle(tester);
    expect(on(), isFalse);
    answer = true;
    await tester.tap(find.byKey(const Key('appLock.switch')));
    await settle(tester);
    expect(on(), isTrue);
    expect(find.text('1 minute'), findsOneWidget);
    debugDefaultTargetPlatformOverride = null;
  });
}
