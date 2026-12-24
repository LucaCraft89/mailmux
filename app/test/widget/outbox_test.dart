import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/offline/offline_cache.dart';
import 'package:mailmux/core/providers.dart';
import 'package:mailmux/core/storage/credential_store.dart';
import 'package:mailmux/features/compose/compose_draft.dart';
import 'package:mailmux/features/compose/compose_screen.dart';
import 'package:mailmux/features/compose/outbox.dart';
import 'package:mailmux/features/theme/theme_controller.dart';
import 'package:mailmux/l10n/l10n.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../helpers/fakes.dart';

import 'package:mailmux/core/toast/toast_host.dart';
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/features/compose/send_toasts.dart';

Map<String, dynamic> queued(String id, {String status = 'pending'}) => {
  'id': id,
  'account_id': accountId,
  'to': ['bob@example.org'],
  'subject': 'Queued $id',
  'send_at': DateTime.now()
      .add(const Duration(hours: 5))
      .toUtc()
      .toIso8601String(),
  'status': status,
  'attempts': 0,
  'last_error': null,
};

void main() {
  late List<Map<String, dynamic>> outbox;

  Future<List<http.Request>> pump(
    WidgetTester tester,
    Widget Function(BuildContext) home, {
    Map<String, Object> prefsInit = const {},
  }) async {
    SharedPreferences.setMockInitialValues(prefsInit);
    final prefs = await SharedPreferences.getInstance();
    final reqs = <http.Request>[];
    tester.view.physicalSize = const Size(1000, 1000);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      ProviderScope(
        overrides: [
          sharedPreferencesProvider.overrideWithValue(prefs),
          credentialStoreProvider.overrideWithValue(
            MemoryCredentialStore({
              'server_url': 'https://mail.example.com',
              'session_token': 'tok',
            }),
          ),
          offlineStoreProvider.overrideWithValue(null),
          sseClientProvider.overrideWithValue(SilentSse()),
          httpClientProvider.overrideWithValue(
            RecordingClient((req) {
              final p = req.url.path;
              if (p == '/api/v1/send') {
                final b = jsonDecode(req.body) as Map<String, dynamic>;
                final at =
                    b['send_at'] as String? ??
                    DateTime.now()
                        .add(Duration(seconds: b['delay_secs'] as int))
                        .toUtc()
                        .toIso8601String();
                outbox.add({...queued('q9'), 'send_at': at});
                return jsonResponse({
                  'ok': true,
                  'outbox_id': 'q9',
                  'send_at': at,
                });
              }
              final m = RegExp(r'^/api/v1/outbox/([^/]+)(/send)?$')
                  .firstMatch(p);
              if (m != null) {
                outbox.removeWhere((q) => q['id'] == m[1]);
                if (m[2] != null) return jsonResponse({'ok': true});
                return jsonResponse({
                  'account_id': accountId,
                  'to': ['Bob <bob@example.org>'],
                  'cc': <String>[],
                  'bcc': <String>[],
                  'subject': 'Taken back',
                  'text': 'Body again',
                });
              }
              return switch (p) {
                '/api/v1/setup' => jsonResponse({'needs_setup': false}),
                '/api/v1/auth/me' => jsonResponse(meJson()),
                '/api/v1/accounts' => jsonResponse([accountJson()]),
                '/api/v1/outbox' => jsonResponse(outbox),
                _ => jsonResponse({'error': 'not found'}, 404),
              };
            }, reqs),
          ),
        ],
        child: MaterialApp(
          builder: (c, child) => ToastHost(child: child!),
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          home: Builder(builder: home),
        ),
      ),
    );
    await settle(tester);
    return reqs;
  }

  Widget opener(BuildContext c) => Scaffold(
    body: Center(
      child: FilledButton(
        onPressed: () => openComposer(
          c,
          const ComposeDraft(to: ['bob@example.org'], subject: 'Hi'),
        ),
        child: const Text('open'),
      ),
    ),
  );

  setUp(() => outbox = []);

  testWidgets('send waits the undo delay; Undo reopens the composer', (
    tester,
  ) async {
    final reqs = await pump(
      tester,
      opener,
      prefsInit: cachedPrefs({
        'sending': {'undo_secs': 20},
      }),
    );
    await tester.tap(find.text('open'));
    await settle(tester);
    await tester.tap(find.byKey(const Key('compose.send')));
    await settle(tester);

    final sent = reqs.singleWhere((r) => r.url.path == '/api/v1/send');
    expect(jsonDecode(sent.body)['delay_secs'], 20);
    expect(find.byType(ComposeScreen), findsNothing);
    expect(find.text('Sending…'), findsOneWidget);

    await tester.tap(find.byKey(const Key('sent.undo')));
    await settle(tester);
    expect(
      reqs.any(
        (r) => r.method == 'DELETE' && r.url.path == '/api/v1/outbox/q9',
      ),
      isTrue,
    );
    expect(find.byType(ComposeScreen), findsOneWidget);
    expect(find.text('Taken back'), findsOneWidget);
    expect(find.text('Body again'), findsOneWidget);
  });

  testWidgets(
    'the send toast turns green when sent, red with Retry on failure',
    (tester) async {
      final reqs = await pump(
        tester,
        opener,
        prefsInit: cachedPrefs({
          'sending': {'undo_secs': 20},
        }),
      );
      await tester.tap(find.text('open'));
      await settle(tester);
      await tester.tap(find.byKey(const Key('compose.send')));
      await settle(tester);
      final sends = ProviderScope.containerOf(
        tester.element(find.byType(Scaffold).first),
      ).read(sendToastsProvider);

      sends.onStatus(const OutboxStatusEvent('q9', 'sent', null));
      await settle(tester);
      expect(find.text('Sending…'), findsNothing);
      expect(find.text('Message sent'), findsOneWidget);
      expect(find.byKey(const Key('sent.view')), findsOneWidget);
      expect(find.byKey(const Key('sent.undo')), findsNothing);

      // A failure of a message nobody is watching still shows, in red.
      sends.onStatus(const OutboxStatusEvent('q7', 'failed', 'smtp down'));
      await settle(tester);
      expect(find.text('Not sent: smtp down'), findsOneWidget);
      final card = tester.widget<Material>(
        find
            .ancestor(
              of: find.text('Not sent: smtp down'),
              matching: find.byType(Material),
            )
            .first,
      );
      final cs = Theme.of(tester.element(find.text('open'))).colorScheme;
      expect(card.color, cs.errorContainer);
      await tester.tap(find.byKey(const Key('sent.retry')));
      await settle(tester);
      expect(
        reqs.any(
          (r) => r.method == 'POST' && r.url.path == '/api/v1/outbox/q7/send',
        ),
        isTrue,
      );
      expect(find.text('Not sent: smtp down'), findsNothing);
      // Let the toasts' timers run out.
      await tester.pump(const Duration(minutes: 5));
    },
  );

  testWidgets('undo off sends without a delay', (tester) async {
    final reqs = await pump(
      tester,
      opener,
      prefsInit: cachedPrefs({
        'sending': {'undo_secs': 0},
      }),
    );
    await tester.tap(find.text('open'));
    await settle(tester);
    await tester.tap(find.byKey(const Key('compose.send')));
    await settle(tester);
    final sent = reqs.singleWhere((r) => r.url.path == '/api/v1/send');
    expect((jsonDecode(sent.body) as Map).containsKey('delay_secs'), isFalse);
  });

  testWidgets('schedule send uses the preset time', (tester) async {
    final reqs = await pump(tester, opener);
    await tester.tap(find.text('open'));
    await settle(tester);
    await tester.tap(find.byKey(const Key('compose.schedule')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('schedule.preset0')));
    await settle(tester);

    final sent = reqs.singleWhere((r) => r.url.path == '/api/v1/send');
    final at = DateTime.parse(jsonDecode(sent.body)['send_at'] as String);
    expect(at.toLocal(), schedulePresets(DateTime.now()).first);
    expect(textContaining('Scheduled for'), findsWidgets);
  });

  test('presets are tomorrow 8 and 13, and the next Monday 8', () {
    final p = schedulePresets(DateTime(2026, 12, 19, 22)); // a Saturday
    expect(p, [
      DateTime(2026, 12, 20, 8),
      DateTime(2026, 12, 20, 13),
      DateTime(2026, 12, 21, 8),
    ]);
    // On a Monday "Monday morning" is next week's.
    expect(
      schedulePresets(DateTime(2026, 12, 21, 9))[2],
      DateTime(2026, 12, 28, 8),
    );
  });

  testWidgets('outbox lists queued mail; send now and delete', (tester) async {
    outbox = [queued('q1'), queued('q2')];
    final reqs = await pump(tester, (_) => const OutboxScreen());
    expect(find.text('Queued q1'), findsOneWidget);
    expect(find.text('Queued q2'), findsOneWidget);

    await tester.tap(find.byKey(const Key('outbox.q1.send')));
    await settle(tester);
    expect(
      reqs.any(
        (r) => r.method == 'POST' && r.url.path == '/api/v1/outbox/q1/send',
      ),
      isTrue,
    );
    expect(find.text('Queued q1'), findsNothing);

    await tester.tap(find.byKey(const Key('outbox.q2.delete')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('outbox.confirmDelete')));
    await settle(tester);
    expect(
      reqs.any(
        (r) => r.method == 'DELETE' && r.url.path == '/api/v1/outbox/q2',
      ),
      isTrue,
    );
    expect(find.byKey(const Key('outbox.empty')), findsOneWidget);
  });
}
