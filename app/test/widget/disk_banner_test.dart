import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/sse/sse_client.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  http.Response route(http.Request req) => switch (req.url.path) {
    '/api/v1/setup' => jsonResponse({'needs_setup': false}),
    '/api/v1/auth/me' => jsonResponse(meJson()),
    '/api/v1/accounts' => jsonResponse([accountJson()]),
    '/api/v1/threads' || '/api/v1/mailboxes' => jsonResponse([]),
    _ => jsonResponse({'error': 'not found'}, 404),
  };

  testWidgets('a full disk shows until there is room; warnings can be closed', (
    tester,
  ) async {
    final sse = SilentSse();
    await pumpApp(
      tester,
      handler: route,
      sse: sse,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
    );
    Future<void> disk(String level, int free) async {
      sse.controllers.last.add(
        SseMessage('{"type":"disk","level":"$level","free_mb":$free}'),
      );
      await settle(tester);
    }

    final low = find.byKey(const Key('banner.diskLow'));
    final full = find.byKey(const Key('banner.diskFull'));
    await disk('low', 2500);
    expect(low, findsOneWidget);
    expect(textContaining('2.4 GB left'), findsWidgets);
    await tester.tap(
      find.descendant(of: low, matching: find.byType(TextButton)),
    );
    await settle(tester);
    expect(low, findsNothing);
    await disk('low', 2400);
    expect(low, findsNothing);

    await disk('full', 900);
    expect(textContaining('900 MB left'), findsWidgets);
    // Others are not told how much is left.
    await disk('full', 0);
    expect(textContaining('New mail waits'), findsWidgets);
    await disk('ok', 0);
    expect(full, findsNothing);

    Future<void> clock(int ahead) async {
      sse.controllers.last.add(
        SseMessage('{"type":"clock","ahead_secs":$ahead}'),
      );
      await settle(tester);
    }

    final wrong = find.byKey(const Key('banner.clock'));
    await clock(200);
    expect(textContaining('3 minutes fast'), findsWidgets);
    await clock(-7300);
    expect(textContaining('2 hours slow'), findsWidgets);
    await tester.tap(
      find.descendant(of: wrong, matching: find.byType(TextButton)),
    );
    await settle(tester);
    expect(wrong, findsNothing);
    await clock(-7400);
    expect(wrong, findsNothing);
    await clock(0);
    await clock(45);
    expect(textContaining('45 seconds fast'), findsWidgets);
    await clock(0);
    expect(wrong, findsNothing);

    final backup = find.byKey(const Key('banner.backup'));
    sse.controllers.last.add(
      const SseMessage('{"type":"backup","failing":false,"copy_failing":true}'),
    );
    await settle(tester);
    expect(backup, findsOneWidget);
    sse.controllers.last.add(
      const SseMessage(
        '{"type":"backup","failing":false,"copy_failing":false}',
      ),
    );
    await settle(tester);
    expect(backup, findsNothing);
  });

  testWidgets('says when the mail server refuses to move messages', (
    tester,
  ) async {
    final sse = SilentSse();
    await pumpApp(
      tester,
      handler: route,
      sse: sse,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
    );
    sse.controllers.last.add(
      SseMessage(
        '{"type":"changes_refused","account_id":"$accountId","messages":3,'
        '"error":"permanent error: Quota exceeded"}',
      ),
    );
    await settle(tester);
    expect(textContaining('3 messages are back where they were'), findsWidgets);
    expect(textContaining(') Quota exceeded'), findsNothing);
    expect(textContaining('). Quota exceeded'), findsWidgets);
    await tester.pump(const Duration(seconds: 30));
  });
}
