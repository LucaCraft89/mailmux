import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/mail/thread_list.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  Map<String, String> loggedIn() => {
    'server_url': 'https://mail.example.com',
    'session_token': 'tok',
  };

  http.Response route(http.Request req, {List<Map<String, dynamic>>? page2}) {
    switch (req.url.path) {
      case '/api/v1/setup':
        return jsonResponse({'needs_setup': false});
      case '/api/v1/auth/me':
        return jsonResponse(meJson());
      case '/api/v1/accounts':
        return jsonResponse([accountJson()]);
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

  testWidgets('renders participants, unread bold, star and account dot', (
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
    expect(find.byKey(const Key('dot.$accountId')), findsWidgets);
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
}
