import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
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

  testWidgets('pictures load, mixed views badge the account, avatar selects', (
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
    expect(tester.widget<SenderAvatar>(avatar).badge, isNotNull);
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
}
