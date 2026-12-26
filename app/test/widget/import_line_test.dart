import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/core/sse/sse_client.dart';
import 'package:mailmux/features/accounts/import_line.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  test('the time left follows the pace of the last minutes', () {
    final t = DateTime(2026);
    DateTime at(int secs) => t.add(Duration(seconds: secs));
    final p = ImportPace()..add(at(0), 1000);
    expect(p.left(4000), isNull);
    p.add(at(10), 1500);
    // Too short to say.
    expect(p.left(4000), isNull);
    p.add(at(60), 2000);
    expect(p.left(4000), const Duration(minutes: 2));
    expect(p.left(null), isNull);
    expect(p.left(2000), Duration.zero);
    // It got slower: what was before the window does not count.
    p
      ..add(at(660), 2100)
      ..add(at(1260), 2200);
    expect(p.left(2300), const Duration(minutes: 10));
    // Started over.
    p.add(at(1300), 0);
    expect(p.left(2300), isNull);
  });

  Future<SilentSse> start(WidgetTester tester, {bool done = false}) async {
    final sse = SilentSse();
    await pumpApp(
      tester,
      size: const Size(400, 800),
      stored: const {
        'server_url': 'https://mail.example.com',
        'session_token': 'tok',
      },
      sse: sse,
      handler: (r) => switch (r.url.path) {
        '/api/v1/setup' => jsonResponse({'needs_setup': false}),
        '/api/v1/auth/me' => jsonResponse(meJson()),
        '/api/v1/accounts' => jsonResponse([
          {
            ...accountJson(),
            'import_done': done,
            'import_progress': {'done': 12300, 'total': 40000},
          },
        ]),
        '/api/v1/threads' => jsonResponse([threadJson('t0', 'Was here')]),
        _ => jsonResponse({'error': 'not found'}, 404),
      },
    );
    return sse;
  }

  testWidgets('the inbox shows a running import until it is done', (
    tester,
  ) async {
    final sse = await start(tester);
    final line = find.byKey(const Key('import.line'));
    expect(line, findsOneWidget);
    expect(find.text('Importing Work · 12,300 of 40,000'), findsOneWidget);
    sse.controllers.last.add(
      SseMessage(
        '{"type":"import_progress","account_id":"$accountId","done":40000,"total":40000}',
      ),
    );
    await settle(tester);
    expect(line, findsNothing);
  });

  testWidgets('the time left takes the place of the numbers', (tester) async {
    await start(tester);
    final c = ProviderScope.containerOf(
      tester.element(find.byKey(const Key('import.line'))),
    );
    final t = DateTime(2026);
    final left = c.read(importLeftProvider.notifier);
    left.saw(accountId, const ImportProgress(done: 100, total: 40000), now: t);
    left.saw(
      accountId,
      const ImportProgress(done: 10000, total: 40000),
      now: t.add(const Duration(hours: 1)),
    );
    await settle(tester);
    expect(find.text('Importing Work · about 3 hours left'), findsOneWidget);
  });

  testWidgets('it can be closed, and leads to the accounts', (tester) async {
    await start(tester);
    await tester.tap(find.byKey(const Key('import.line')));
    await settle(tester);
    expect(find.byKey(Key('account.$accountId')), findsOneWidget);
    await tester.pageBack();
    await settle(tester);
    await tester.tap(find.byKey(const Key('import.close')));
    await settle(tester);
    expect(find.byKey(const Key('import.line')), findsNothing);
  });

  testWidgets('nothing shows without an import', (tester) async {
    await start(tester, done: true);
    expect(find.byKey(const Key('import.line')), findsNothing);
  });
}
