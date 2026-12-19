import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/mail/thread_list.dart';
import 'package:mailmux/features/mail/thread_view.dart';
import 'package:mailmux/features/shell/home_shell.dart';
import 'package:mailmux/features/shell/layout_prefs.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../helpers/fakes.dart';

void main() {
  final loggedIn = {
    'server_url': 'https://mail.example.com',
    'session_token': 'tok',
  };

  http.Response route(http.Request req) {
    final p = req.url.path;
    if (p.startsWith('/api/v1/threads/t')) {
      final id = p.split('/').last;
      return jsonResponse([
        {
          'id': 'm-$id',
          'account_id': accountId,
          'thread_id': id,
          'subject': 'Subject $id',
          'from_addr': 'a@example.com',
          'is_seen': true,
        },
      ]);
    }
    return switch (p) {
      '/api/v1/setup' => jsonResponse({'needs_setup': false}),
      '/api/v1/auth/me' => jsonResponse(meJson()),
      '/api/v1/accounts' => jsonResponse([accountJson()]),
      '/api/v1/mailboxes' => jsonResponse([]),
      '/api/v1/threads' => jsonResponse([
        for (final id in ['t0', 't1']) threadJson(id, 'Subject $id'),
      ]),
      _ => jsonResponse({'error': 'not found'}, 404),
    };
  }

  Future<void> pump(WidgetTester tester, String mode, {Size? size}) => pumpApp(
    tester,
    stored: loggedIn,
    handler: route,
    size: size ?? const Size(1400, 900),
    initialPrefs: cachedPrefs({
      'layout': {'reading_pane': mode},
    }),
  );

  double rowWidth(WidgetTester tester) =>
      tester.getSize(find.byType(ThreadTile).first).width;

  testWidgets('no reading pane: wide rows, a conversation replaces the list', (
    tester,
  ) async {
    await pump(tester, 'none');
    expect(rowWidth(tester), greaterThan(wideRowWidth));
    // One line: subject and snippet share a line.
    expect(textContaining('Subject t0  —  '), findsWidgets);

    await tester.tap(find.byType(ThreadTile).first);
    await settle(tester);
    expect(find.byType(ThreadView), findsOneWidget);
    expect(find.byType(ThreadTile), findsNothing);

    await tester.tap(find.byKey(const Key('thread.close')));
    await settle(tester);
    expect(find.byType(ThreadView), findsNothing);
    expect(find.byType(ThreadTile), findsWidgets);
  });

  testWidgets('reading pane below: list on top across the width', (
    tester,
  ) async {
    await pump(tester, 'below');
    final list = tester.getRect(find.byType(ThreadTile).first);
    final empty = tester.getRect(find.byKey(const Key('pane.handle')));
    expect(list.bottom, lessThan(empty.top + 1));
    expect(rowWidth(tester), greaterThan(wideRowWidth));
  });

  testWidgets('dragging the gap resizes the list and is remembered here', (
    tester,
  ) async {
    await pump(tester, 'right');
    final before = rowWidth(tester);
    expect(before, lessThan(wideRowWidth));
    await tester.drag(
      find.byKey(const Key('pane.handle')),
      const Offset(-80, 0),
    );
    await settle(tester);
    expect(rowWidth(tester), lessThan(before - 50));
    final prefs = await SharedPreferences.getInstance();
    expect(
      prefs.getDouble('layout.list_width'),
      lessThan(PaneSizes.defaultListWidth - 50),
    );
  });

  testWidgets('the wide drawer folds into the rail and back', (tester) async {
    await pump(tester, 'right');
    expect(find.byType(MailDrawer), findsOneWidget);
    await tester.tap(find.byKey(const Key('drawer.collapse')));
    await settle(tester);
    expect(find.byType(MailDrawer), findsNothing);
    expect(find.byType(NavigationRail), findsOneWidget);
    final prefs = await SharedPreferences.getInstance();
    expect(prefs.getBool('layout.drawer_collapsed'), isTrue);

    await tester.tap(find.byKey(const Key('rail.menu')));
    await settle(tester);
    expect(find.byType(MailDrawer), findsOneWidget);
    expect(ReadingPane.values, hasLength(3));
  });
}
