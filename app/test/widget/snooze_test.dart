import 'dart:convert';

import 'package:flutter/services.dart';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/mail/snooze.dart';
import 'package:mailmux/features/mail/thread_list.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  group('snoozeChoices', () {
    List<String> keys(DateTime now) =>
        snoozeChoices(now).map((c) => c.key).toList();

    test('a weekday morning offers everything', () {
      final now = DateTime(2026, 12, 15, 10); // Tuesday
      final c = {for (final x in snoozeChoices(now)) x.key: x.at};
      expect(c['later'], DateTime(2026, 12, 15, 13));
      expect(c['tomorrow'], DateTime(2026, 12, 16, 8));
      expect(c['weekend'], DateTime(2026, 12, 19, 8));
      expect(c['nextWeek'], DateTime(2026, 12, 21, 8));
    });

    test('late evenings and weekends drop what no longer fits', () {
      expect(keys(DateTime(2026, 12, 19, 22)), ['tomorrow', 'nextWeek']);
      expect(
        snoozeChoices(DateTime(2026, 12, 19, 22)).last.at,
        DateTime(2026, 12, 21, 8),
      );
      expect(keys(DateTime(2026, 12, 18, 19)), ['tomorrow', 'nextWeek']);
      // On a Monday, "next week" is a week away.
      expect(
        snoozeChoices(DateTime(2026, 12, 21, 9)).last.at,
        DateTime(2026, 12, 28, 8),
      );
    });
  });

  late Set<String> inbox;
  late List<Map<String, dynamic>> snoozes;
  setUp(() {
    inbox = {'t0', 't1', 't2'};
    snoozes = [];
  });

  http.Response route(http.Request req) {
    switch (req.url.path) {
      case '/api/v1/setup':
        return jsonResponse({'needs_setup': false});
      case '/api/v1/auth/me':
        return jsonResponse(meJson());
      case '/api/v1/accounts':
        return jsonResponse([accountJson()]);
      case '/api/v1/mailboxes':
        return jsonResponse([]);
      case '/api/v1/threads':
        return jsonResponse([
          for (final id in ['t0', 't1', 't2'])
            if (inbox.contains(id))
              {
                ...threadJson(id, 'Subject $id'),
                if (id == 't0') 'snoozed_until': '2026-12-21T07:00:00Z',
              },
        ]);
      case '/api/v1/threads/snooze':
        final body = jsonDecode(req.body) as Map<String, dynamic>;
        snoozes.add(body);
        final ids = (body['thread_ids'] as List).cast<String>();
        body['until'] == null ? inbox.addAll(ids) : inbox.removeAll(ids);
        return jsonResponse({'changed': ids.length});
    }
    return jsonResponse({'error': 'not found'}, 404);
  }

  testWidgets('snooze from the selection bar, then Undo', (tester) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
    );
    expect(find.byType(ThreadTile), findsNWidgets(3));
    // A snoozed thread shows when it comes back.
    expect(find.byKey(const Key('thread.snoozedUntil')), findsOneWidget);

    await tester.tap(find.byKey(const Key('select.t1')));
    await settle(tester, 4);
    await tester.tap(find.byKey(const Key('bulk.snooze')));
    await settle(tester);
    expect(find.byKey(const Key('snooze.dialog')), findsOneWidget);
    await tester.tap(find.byKey(const Key('snooze.tomorrow')));
    await settle(tester);

    expect(snoozes.single['thread_ids'], ['t1']);
    final until = DateTime.parse(snoozes.single['until'] as String).toLocal();
    expect(until.hour, 8);
    expect(until.isAfter(DateTime.now()), isTrue);
    expect(find.byType(ThreadTile), findsNWidgets(2));
    expect(textContaining('snoozed until'), findsWidgets);

    await tester.tap(find.text('Undo'));
    await settle(tester);
    expect(snoozes.last, {
      'thread_ids': ['t1'],
      'until': null,
    });
    expect(find.byType(ThreadTile), findsNWidgets(3));
  });

  testWidgets('b opens the snooze picker for the open conversation', (
    tester,
  ) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
    );
    await tester.tap(find.byKey(const Key('select.t2')));
    await settle(tester, 4);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyB);
    await settle(tester);
    expect(find.byKey(const Key('snooze.dialog')), findsOneWidget);
    await tester.tap(find.byKey(const Key('snooze.nextWeek')));
    await settle(tester);
    expect(snoozes.single['thread_ids'], ['t2']);
  });
}
