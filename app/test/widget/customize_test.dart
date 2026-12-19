import 'dart:convert';

import 'package:flutter/gestures.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/prefs/ui_prefs.dart';
import 'package:mailmux/features/mail/thread_list.dart';
import 'package:mailmux/features/mail/thread_view.dart';
import 'package:mailmux/features/settings/customize_screen.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  final loggedIn = {
    'server_url': 'https://mail.example.com',
    'session_token': 'tok',
  };
  late Set<String> inbox;
  late List<Map<String, dynamic>> actions;
  late List<({String id, Map<String, dynamic> body})> flags;
  late List<http.Request> requests;
  // The server's copy of the synced preferences.
  late Map<String, dynamic> prefs;
  late int revision;

  setUp(() {
    prefs = {};
    revision = 1;
    inbox = {'t0', 't1'};
    actions = [];
    flags = [];
    requests = [];
  });

  http.Response route(http.Request req) {
    final p = req.url.path;
    if (p == '/api/v1/prefs') {
      if (req.method == 'PATCH') {
        prefs =
            mergePatch(prefs, jsonDecode(req.body))! as Map<String, dynamic>;
        revision++;
      }
      return jsonResponse({'revision': revision, 'doc': prefs});
    }
    if (p.startsWith('/api/v1/threads/') && p.endsWith('/flags')) {
      flags.add((
        id: p.split('/')[4],
        body: jsonDecode(req.body) as Map<String, dynamic>,
      ));
      return jsonResponse({'ok': true});
    }
    if (p == '/api/v1/threads/t0') {
      return jsonResponse([
        {
          'id': 'm0',
          'account_id': accountId,
          'thread_id': 't0',
          'subject': 'Subject t0',
          'from_addr': 'alice@example.com',
          'is_seen': true,
          'mailboxes': ['INBOX'],
        },
      ]);
    }
    return switch (p) {
      '/api/v1/setup' => jsonResponse({'needs_setup': false}),
      '/api/v1/auth/me' => jsonResponse(meJson()),
      '/api/v1/accounts' => jsonResponse([accountJson()]),
      '/api/v1/mailboxes' => jsonResponse([
        for (final (id, name) in [('mb-a', 'Alpha'), ('mb-b', 'Beta')])
          {
            'id': id,
            'account_id': accountId,
            'name': name,
            'role': 'custom',
            'selectable': true,
          },
      ]),
      '/api/v1/threads' => jsonResponse([
        for (final id in ['t0', 't1'])
          if (inbox.contains(id)) threadJson(id, 'Subject $id'),
      ]),
      '/api/v1/threads/actions' => () {
        final body = jsonDecode(req.body) as Map<String, dynamic>;
        actions.add(body);
        inbox.removeAll((body['thread_ids'] as List).cast<String>());
        return jsonResponse({
          'changed': (body['thread_ids'] as List).length,
          'skipped': [],
        });
      }(),
      _ => jsonResponse({'error': 'not found'}, 404),
    };
  }

  Future<void> pump(
    WidgetTester tester,
    Map<String, dynamic> doc, {
    Size size = const Size(1400, 900),
  }) {
    prefs = doc;
    return pumpApp(
      tester,
      stored: loggedIn,
      handler: route,
      requests: requests,
      size: size,
      initialPrefs: cachedPrefs(doc),
    );
  }

  testWidgets('each swipe direction runs its own action', (tester) async {
    await pump(tester, {
      'actions': {'swipe_start': 'toggle_read', 'swipe_end': 'trash'},
    }, size: const Size(400, 800));
    // Right: mark read; the row springs back and stays.
    await tester.drag(find.text('Subject t0'), const Offset(300, 0));
    await settle(tester);
    expect(flags.single.id, 't0');
    expect(flags.single.body, {'seen': false}); // it was read
    expect(find.text('Subject t0'), findsOneWidget);
    expect(actions, isEmpty);

    // Left: delete.
    await tester.drag(find.text('Subject t1'), const Offset(-300, 0));
    await settle(tester);
    expect(actions.single, {
      'thread_ids': ['t1'],
      'op': 'trash',
    });
    expect(find.text('Subject t1'), findsNothing);
  });

  testWidgets('a swipe that does not apply in a folder is off there', (
    tester,
  ) async {
    await pump(tester, {
      'actions': {'swipe_start': 'none', 'swipe_end': 'none'},
    }, size: const Size(400, 800));
    expect(find.byType(Dismissible), findsNothing);
  });

  testWidgets('hovering a row shows its buttons; they act on that row', (
    tester,
  ) async {
    await pump(tester, {
      'actions': {
        'hover': ['trash', 'star', 'toggle_read'],
      },
    });
    expect(
      tester
          .widget<AnimatedOpacity>(
            find
                .ancestor(
                  of: find.byKey(const Key('hover.trash.t0')),
                  matching: find.byType(AnimatedOpacity),
                )
                .first,
          )
          .opacity,
      0,
    );
    final mouse = await tester.createGesture(kind: PointerDeviceKind.mouse);
    await mouse.addPointer(location: tester.getCenter(find.text('Subject t0')));
    await tester.pump();
    await settle(tester);
    // Star is left out: the row's own star is always there.
    expect(find.byKey(const Key('hover.star.t0')), findsOneWidget);
    expect(find.byKey(const Key('hover.toggle_read.t0')), findsOneWidget);
    await tester.tap(find.byKey(const Key('hover.trash.t0')));
    await settle(tester);
    expect(actions.single['op'], 'trash');
    expect(actions.single['thread_ids'], ['t0']);
    await mouse.removePointer();
  });

  testWidgets('the toolbar shows the picked buttons; the rest are in ⋯', (
    tester,
  ) async {
    await pump(tester, {
      'actions': {
        'toolbar': ['toggle_read', 'trash'],
      },
    });
    await tester.tap(find.text('Subject t0'));
    await settle(tester);
    expect(find.byType(ThreadView), findsOneWidget);
    expect(find.byKey(const Key('action.archive')), findsNothing);
    expect(find.byKey(const Key('action.trash')), findsOneWidget);
    await tester.tap(find.byKey(const Key('action.more')));
    await settle(tester);
    expect(find.byKey(const Key('menu.archive')), findsOneWidget);
    expect(find.byKey(const Key('menu.star')), findsOneWidget);
    await tester.tapAt(const Offset(5, 5)); // close the menu
    await settle(tester);

    // Mark as unread: newest message unread, pane closes, row is unread.
    await tester.tap(find.byKey(const Key('action.toggle_read')));
    await settle(tester);
    expect(flags.last.body, {'seen': false});
    expect(find.byType(ThreadView), findsNothing);
  });

  testWidgets('navigation follows the saved order; hidden ones are in More', (
    tester,
  ) async {
    await pump(tester, {
      'nav': {
        'folders': ['sent', 'inbox'],
        'labels': ['mb-b'],
        'hidden': ['folder:spam', 'label:mb-a'],
      },
    });
    double y(String key) => tester.getTopLeft(find.byKey(Key(key))).dy;
    expect(y('drawer.folder.sent'), lessThan(y('drawer.folder.inbox')));
    expect(find.byKey(const Key('drawer.folder.spam')), findsNothing);
    expect(find.byKey(const Key('drawer.mailbox.mb-a')), findsNothing);
    expect(find.byKey(const Key('drawer.mailbox.mb-b')), findsOneWidget);

    await tester.tap(find.byKey(const Key('drawer.more')));
    await settle(tester);
    expect(find.byKey(const Key('drawer.folder.spam')), findsOneWidget);
    expect(find.byKey(const Key('drawer.mailbox.mb-a')), findsOneWidget);
    // The hidden folder still works.
    await tester.tap(find.byKey(const Key('drawer.folder.spam')));
    await settle(tester);
    expect(
      requests.any(
        (r) =>
            r.url.path == '/api/v1/threads' &&
            r.url.queryParameters['role'] == 'spam',
      ),
      isTrue,
    );
  });

  testWidgets('Customize changes apply at once and reset', (tester) async {
    Finder page() => find
        .descendant(
          of: find.byType(CustomizeScreen),
          matching: find.byType(Scrollable),
        )
        .first;
    await pump(tester, {});
    final nav = tester.state<NavigatorState>(find.byType(Navigator).first);
    nav.push(MaterialPageRoute<void>(builder: (_) => const CustomizeScreen()));
    await settle(tester);

    // Hide Spam from the navigation.
    final spam = find.byKey(const Key('customize.folder.spam.switch'));
    await tester.scrollUntilVisible(spam, 200, scrollable: page());
    await tester.ensureVisible(spam);
    await settle(tester);
    await tester.tap(spam);
    await settle(tester);
    // Pick row buttons: Spam joins as the 4th; then the list is full.
    final hoverSpam = find.byKey(const Key('customize.hover.spam'));
    await tester.scrollUntilVisible(hoverSpam, -200, scrollable: page());
    await tester.ensureVisible(hoverSpam);
    await settle(tester);
    await tester.tap(hoverSpam);
    await settle(tester);
    expect(
      tester
          .widget<FilterChip>(find.byKey(const Key('customize.hover.move')))
          .onSelected,
      isNull,
    );

    nav.pop();
    await settle(tester);
    expect(find.byKey(const Key('drawer.folder.spam')), findsNothing);
    expect(find.byKey(const Key('drawer.more')), findsOneWidget);

    nav.push(MaterialPageRoute<void>(builder: (_) => const CustomizeScreen()));
    await settle(tester);
    final reset = find.byKey(const Key('customize.nav.reset'));
    await tester.scrollUntilVisible(reset, 200, scrollable: page());
    await tester.ensureVisible(reset);
    await settle(tester);
    await tester.tap(reset);
    await settle(tester);
    nav.pop();
    await settle(tester);
    expect(find.byKey(const Key('drawer.folder.spam')), findsOneWidget);
    expect(find.byType(ThreadTile), findsNWidgets(2));
  });
}
