import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/accounts/address_marks.dart';
import 'package:mailmux/core/sse/sse_client.dart';
import 'package:mailmux/core/widgets/sender_avatar.dart';
import 'package:mailmux/features/mail/thread_list.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  Map<String, String> loggedIn() => {
    'server_url': 'https://mail.example.com',
    'session_token': 'tok',
  };

  http.Response route(
    http.Request req, {
    List<Map<String, dynamic>>? page2,
    bool twoAccounts = false,
    Uint8List? picture,
  }) {
    switch (req.url.path) {
      case '/api/v1/avatars':
        return picture == null
            ? jsonResponse({'error': 'not found'}, 404)
            : http.Response.bytes(picture, 200);
      case '/api/v1/setup':
        return jsonResponse({'needs_setup': false});
      case '/api/v1/auth/me':
        return jsonResponse(meJson());
      case '/api/v1/accounts':
        return jsonResponse([
          accountJson(),
          if (twoAccounts)
            {...accountJson(), 'id': 'acc2', 'email': 'other@example.com'},
        ]);
      case '/api/v1/threads':
        if (req.url.queryParameters['before'] != null) {
          return jsonResponse(page2 ?? []);
        }
        final limit = int.parse(req.url.queryParameters['limit'] ?? '50');
        return jsonResponse([
          threadJson('t0', 'Unread thread', unread: 1, flagged: true),
          for (var i = 1; i < limit; i++)
            threadJson(
              't$i',
              'Read thread $i',
              date:
                  '2026-12-${(17 - i % 17).toString().padLeft(2, '0')}T08:00:00Z',
            ),
        ]);
    }
    return jsonResponse({'error': 'not found'}, 404);
  }

  testWidgets('renders participants, unread bold and dotted, star', (
    tester,
  ) async {
    await pumpApp(tester, stored: loggedIn(), handler: (r) => route(r));

    final tiles = find.byType(ThreadTile);
    expect(tiles, findsWidgets);
    final first = tester.widget<ThreadTile>(tiles.first);
    expect(first.thread.subject, 'Unread thread');

    // Unread subject is bold, read subject is not.
    final unreadSubject = tester.widget<RichText>(
      find.descendant(
        of: tiles.first,
        matching: find.byWidgetPredicate(
          (w) => w is RichText && w.text.toPlainText() == 'Unread thread',
        ),
      ),
    );
    expect(unreadSubject.text.style?.fontWeight, FontWeight.w700);
    final readSubject = tester.widget<RichText>(
      find.byWidgetPredicate(
        (w) => w is RichText && w.text.toPlainText() == 'Read thread 1',
      ),
    );
    expect(readSubject.text.style?.fontWeight, FontWeight.w400);

    expect(
      find.descendant(of: tiles.first, matching: find.text('Alice Rossi, Bob')),
      findsOneWidget,
    );
    // Unread dot on the unread row only; letter avatar; one account: no badge.
    expect(find.byKey(const Key('unread.t0')), findsOneWidget);
    expect(find.byKey(const Key('unread.t1')), findsNothing);
    expect(
      find.descendant(
        of: find.byKey(const Key('avatar.t0')),
        matching: find.text('A'),
      ),
      findsOneWidget,
    );
    expect(
      tester.widget<SenderAvatar>(find.byKey(const Key('avatar.t0'))).badge,
      isNull,
    );
    final star = tester.widget<IconButton>(find.byKey(const Key('star.t0')));
    expect(star.isSelected, isTrue);
  });

  testWidgets('scrolling to the end requests the next page with before', (
    tester,
  ) async {
    final reqs = <http.Request>[];
    await pumpApp(
      tester,
      stored: loggedIn(),
      requests: reqs,
      handler: (r) => route(
        r,
        page2: [
          threadJson('old1', 'Older thread', date: '2026-11-01T08:00:00Z'),
        ],
      ),
    );
    await tester.fling(
      find
          .descendant(
            of: find.byType(ThreadList),
            matching: find.byType(Scrollable),
          )
          .first,
      const Offset(0, -20000),
      5000,
    );
    await settle(tester, 40);
    final paged = reqs.where(
      (r) =>
          r.url.path == '/api/v1/threads' &&
          r.url.queryParameters['before'] != null,
    );
    expect(paged, isNotEmpty);
    expect(paged.first.url.queryParameters['before'], isNotEmpty);
    await tester.fling(
      find
          .descendant(
            of: find.byType(ThreadList),
            matching: find.byType(Scrollable),
          )
          .first,
      const Offset(0, -20000),
      5000,
    );
    await settle(tester);
    expect(textContaining('Older thread'), findsWidgets);
  });

  testWidgets('pictures load, mixed views mark the account, avatar selects', (
    tester,
  ) async {
    final png = Uint8List.fromList(
      base64Decode(
        'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgYGD4DwABBAEAwS2OUAAAAABJRU5ErkJggg==',
      ),
    );
    final asked = <Map<String, String>>[];
    await pumpApp(
      tester,
      stored: loggedIn(),
      handler: (r) {
        if (r.url.path == '/api/v1/avatars') asked.add(r.url.queryParameters);
        return route(r, twoAccounts: true, picture: png);
      },
    );
    // Not DMARC-verified: no brand pictures asked for.
    expect(asked, isNotEmpty);
    expect(asked.every((q) => !q.containsKey('verified')), isTrue);
    final avatar = find.byKey(const Key('avatar.t0'));
    expect(
      tester.widget<AddressMark>(find.byKey(const Key('mark.t0'))).color,
      isNotNull,
    );
    expect(
      find.descendant(of: avatar, matching: find.byType(Image)),
      findsOneWidget,
    );

    await tester.tap(find.byKey(const Key('select.t0')));
    await settle(tester);
    expect(tester.widget<SenderAvatar>(avatar).selected, isTrue);
    expect(
      find.descendant(of: avatar, matching: find.byIcon(Icons.check)),
      findsOneWidget,
    );
  });

  testWidgets('new mail leaves a list that is scrolled down where it is', (
    tester,
  ) async {
    final sse = SilentSse();
    final requests = <http.Request>[];
    // 400 threads, a minute apart, on a server with pages like the real one.
    Map<String, dynamic> row(int i) => threadJson(
      't$i',
      'Thread $i',
      date: DateTime.utc(
        2026,
        12,
        1,
      ).subtract(Duration(minutes: i)).toIso8601String(),
    );
    final all = [for (var i = 0; i < 400; i++) row(i)];
    await pumpApp(
      tester,
      stored: loggedIn(),
      sse: sse,
      requests: requests,
      handler: (r) {
        if (r.url.path != '/api/v1/threads') return route(r);
        final q = r.url.queryParameters;
        final from = q['before'] == null
            ? 0
            : all.indexWhere((t) => t['id'] == q['before_id']) + 1;
        return jsonResponse(
          all.skip(from).take(int.parse(q['limit']!)).toList(),
        );
      },
    );
    final list = find.descendant(
      of: find.byType(ThreadList),
      matching: find.byType(Scrollable),
    );
    final pos = tester.state<ScrollableState>(list.first).position;
    while (pos.pixels < 21000) {
      pos.jumpTo(pos.maxScrollExtent);
      await settle(tester, 4);
    }
    pos.jumpTo(20500);
    await settle(tester);
    final seen = tester
        .widgetList<ThreadTile>(find.byType(ThreadTile))
        .elementAt(6)
        .thread
        .id;
    final tile = find.byKey(ValueKey(seen));
    final at = tester.getTopLeft(tile);
    expect(int.parse(seen.substring(1)), greaterThan(200));

    // Two new threads, and one far up is gone.
    all
      ..insertAll(0, [row(-2), row(-1)])
      ..removeAt(50);
    int loads() => requests
        .where(
          (r) =>
              r.url.path == '/api/v1/threads' &&
              r.url.queryParameters['before'] == null,
        )
        .length;
    final before = loads();
    for (var i = 0; i < 10; i++) {
      sse.controllers.last.add(const SseMessage('{"type":"changed"}'));
    }
    await tester.pump();
    await tester.pump();
    await tester.pump();
    expect(tester.getTopLeft(tile), at);
    await settle(tester);
    expect(tester.getTopLeft(tile), at);
    expect(loads(), before + 1, reason: 'the first change, at once');
    await tester.pump(const Duration(seconds: 2));
    await settle(tester);
    expect(loads(), before + 2, reason: 'and the rest together');
    await tester.pump(const Duration(seconds: 5));
    expect(loads(), before + 2);
    expect(tester.getTopLeft(tile), at);

    // At the top, new mail shows at once.
    pos.jumpTo(0);
    await settle(tester);
    all.insert(0, row(-3));
    sse.controllers.last.add(const SseMessage('{"type":"changed"}'));
    await settle(tester);
    expect(find.byKey(const ValueKey('t-3')), findsOneWidget);
    expect(pos.pixels, 0);
  });
}
