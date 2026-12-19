import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;

import '../helpers/fakes.dart';

void main() {
  final loggedIn = {
    'server_url': 'https://mail.example.com',
    'session_token': 'tok',
  };

  http.Response route(http.Request req) {
    return switch (req.url.path) {
      '/api/v1/setup' => jsonResponse({'needs_setup': false}),
      '/api/v1/auth/me' => jsonResponse(meJson()),
      '/api/v1/accounts' => jsonResponse([accountJson()]),
      '/api/v1/threads' => jsonResponse([threadJson('t0', 'Subject t0')]),
      '/api/v1/threads/actions' => jsonResponse({'changed': 1, 'skipped': []}),
      _ => jsonResponse({'error': 'not found'}, 404),
    };
  }

  /// The haptic calls the app makes, as the platform sees them.
  List<String> record(WidgetTester tester) {
    final calls = <String>[];
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async {
        if (call.method == 'HapticFeedback.vibrate') {
          calls.add(call.arguments as String);
        }
        return null;
      },
    );
    addTearDown(
      () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        SystemChannels.platform,
        null,
      ),
    );
    return calls;
  }

  testWidgets('a swipe past the threshold ticks and then taps', (tester) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.android;
    addTearDown(() => debugDefaultTargetPlatformOverride = null);
    final calls = record(tester);
    await pumpApp(
      tester,
      stored: loggedIn,
      handler: route,
      size: const Size(400, 800),
    );
    await tester.drag(find.text('Subject t0'), const Offset(-300, 0));
    await settle(tester);
    expect(calls, contains('HapticFeedbackType.selectionClick'));
    expect(calls, contains('HapticFeedbackType.lightImpact'));
    debugDefaultTargetPlatformOverride = null;
  });

  testWidgets('nothing vibrates when the setting is off', (tester) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.android;
    addTearDown(() => debugDefaultTargetPlatformOverride = null);
    final calls = record(tester);
    await pumpApp(
      tester,
      stored: loggedIn,
      handler: route,
      size: const Size(400, 800),
      initialPrefs: {'haptics': false},
    );
    await tester.drag(find.text('Subject t0'), const Offset(-300, 0));
    await settle(tester);
    expect(calls, isEmpty);
    debugDefaultTargetPlatformOverride = null;
  });

  testWidgets('desktop never vibrates', (tester) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.linux;
    addTearDown(() => debugDefaultTargetPlatformOverride = null);
    final calls = record(tester);
    await pumpApp(
      tester,
      stored: loggedIn,
      handler: route,
      size: const Size(400, 800),
    );
    await tester.drag(find.text('Subject t0'), const Offset(-300, 0));
    await settle(tester);
    expect(calls, isEmpty);
    debugDefaultTargetPlatformOverride = null;
  });
}
