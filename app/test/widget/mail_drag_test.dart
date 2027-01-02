import 'dart:convert';

import 'package:flutter/gestures.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<(String, Map<String, dynamic>)> sent;
  late List<String> asked;

  http.Response route(http.Request req) {
    final p = req.url.path;
    asked.add(p);
    if (req.method == 'POST' && p.startsWith('/api/v1/threads/')) {
      sent.add((
        p.split('/').last,
        jsonDecode(req.body) as Map<String, dynamic>,
      ));
      return jsonResponse({'changed': 1, 'skipped': [], 'ok': true});
    }
    return switch (p) {
      '/api/v1/setup' => jsonResponse({'needs_setup': false}),
      '/api/v1/auth/me' => jsonResponse(meJson()),
      '/api/v1/accounts' => jsonResponse([accountJson()]),
      '/api/v1/tabs' => jsonResponse({'tabs': [], 'senders': []}),
      '/api/v1/labels' => jsonResponse([
        {'id': 'l1', 'name': 'Travel', 'color': 'blue', 'count': 0},
      ]),
      '/api/v1/mailboxes' => jsonResponse([
        for (final (id, name, role) in [
          ('mb-in', 'INBOX', 'inbox'),
          ('mb-a', 'Alpha', 'custom'),
        ])
          {
            'id': id,
            'account_id': accountId,
            'name': name,
            'role': role,
            'selectable': true,
          },
      ]),
      '/api/v1/threads' => jsonResponse([
        for (final id in ['t0', 't1', 't2']) threadJson(id, 'Subject $id'),
      ]),
      _ => jsonResponse({'error': 'not found'}, 404),
    };
  }

  setUp(() {
    sent = [];
    asked = [];
  });

  Future<void> pump(WidgetTester tester, {Size size = const Size(1400, 900)}) =>
      pumpApp(
        tester,
        stored: {
          'server_url': 'https://mail.example.com',
          'session_token': 'tok',
        },
        handler: route,
        size: size,
      );

  Future<TestGesture> lift(WidgetTester tester, String subject) async {
    final at = tester.getCenter(find.textContaining(subject).first);
    final g = await tester.createGesture(kind: PointerDeviceKind.mouse);
    await g.addPointer(location: at);
    await g.moveBy(const Offset(1, 0));
    await tester.pump();
    await g.down(at);
    await g.moveBy(const Offset(-5, 3));
    await g.moveBy(const Offset(-15, 9));
    await tester.pump();
    return g;
  }

  Future<void> drop(WidgetTester tester, TestGesture g, Finder on) async {
    await g.moveTo(tester.getCenter(on));
    await tester.pump();
    await g.up();
    await g.removePointer();
    await settle(tester);
  }

  testWidgets('a mouse drags mail to a folder, label, tab', (tester) async {
    await pump(tester);

    // Nothing to do in Sent, or where it already is.
    late TestGesture g;
    for (final f in ['sent', 'inbox']) {
      g = await lift(tester, 'Subject t2');
      await drop(tester, g, find.byKey(Key('drawer.folder.$f')));
    }
    expect(sent, isEmpty);

    g = await lift(tester, 'Subject t0');
    expect(find.byKey(const Key('mail.dragged')), findsOneWidget);
    await drop(tester, g, find.byKey(const Key('drawer.folder.archive')));
    expect(sent.single.$1, 'actions');
    expect(sent.single.$2['op'], 'archive');
    expect(sent.single.$2['thread_ids'], ['t0']);

    g = await lift(tester, 'Subject t1');
    await drop(tester, g, find.byKey(const Key('drawer.mailbox.mb-a')));
    expect(sent.last.$2['op'], 'move');
    expect(sent.last.$2['mailbox_id'], 'mb-a');

    g = await lift(tester, 'Subject t2');
    await drop(tester, g, find.byKey(const Key('drawer.label.l1')));
    expect(sent.last.$1, 'labels');
    expect(sent.last.$2['label_id'], 'l1');

    g = await lift(tester, 'Subject t2');
    await drop(tester, g, find.byKey(const Key('inbox.tab.social')));
    expect(sent.last.$1, 'tab');
    expect(sent.last.$2['tab'], 'social');
  });

  testWidgets('ticked conversations go along', (tester) async {
    await pump(tester);
    await tester.tap(find.byKey(const Key('select.t0')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('select.t2')));
    await settle(tester);
    final g = await lift(tester, 'Subject t0');
    await drop(tester, g, find.byKey(const Key('drawer.folder.trash')));
    expect(sent.single.$2['thread_ids'], ['t0', 't2']);
  });

  testWidgets('the narrow navigation takes mail too', (tester) async {
    await pump(tester, size: const Size(900, 900));
    final g = await lift(tester, 'Subject t0');
    await drop(
      tester,
      g,
      find.descendant(
        of: find.byType(NavigationRail),
        matching: find.byIcon(Icons.archive_outlined),
      ),
    );
    expect(sent.single.$2['op'], 'archive');
  });

  testWidgets('a hand that shakes still clicks', (tester) async {
    await pump(tester);
    final at = tester.getCenter(find.textContaining('Subject t0').first);
    final g = await tester.createGesture(kind: PointerDeviceKind.mouse);
    await g.addPointer(location: at);
    addTearDown(g.removePointer);
    await g.moveBy(const Offset(1, 0));
    await tester.pump();
    await g.down(at);
    await g.moveBy(const Offset(4, 2));
    await g.up();
    await settle(tester);
    expect(sent, isEmpty);
    expect(asked, contains('/api/v1/threads/t0'));
  });
}
