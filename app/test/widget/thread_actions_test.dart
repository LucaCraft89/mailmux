import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/mail/mail_controllers.dart';
import 'package:mailmux/features/mail/mail_view.dart';
import 'package:mailmux/features/mail/thread_list.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  Map<String, String> loggedIn() => {
    'server_url': 'https://mail.example.com',
    'session_token': 'tok',
  };

  /// A tiny server: three inbox threads; an action removes them unless the
  /// test says the account was skipped.
  late Set<String> inbox;
  late List<Map<String, dynamic>> actions;
  late List<Map<String, dynamic>> skipped;
  late String provider;

  setUp(() {
    inbox = {'t0', 't1', 't2'};
    actions = [];
    skipped = [];
    provider = 'imap';
  });

  http.Response route(http.Request req) {
    final p = req.url.path;
    switch (p) {
      case '/api/v1/setup':
        return jsonResponse({'needs_setup': false});
      case '/api/v1/auth/me':
        return jsonResponse(meJson());
      case '/api/v1/accounts':
        return jsonResponse([
          {...accountJson(), 'provider': provider},
        ]);
      case '/api/v1/mailboxes':
        return jsonResponse([
          for (final (id, name, role, remote) in [
            ('mb-in', 'INBOX', 'inbox', 'INBOX'),
            ('mb-trash', 'Trash', 'trash', 'Trash'),
            ('mb-work', 'Work', 'custom', 'Work'),
            ('mb-all', 'All', 'all', 'All'),
            if (provider == 'graph')
              ('mb-red', 'Red', 'custom', 'category:Red'),
          ])
            {
              'id': id,
              'account_id': accountId,
              'remote_id': remote,
              'name': name,
              'role': role,
              'selectable': true,
            },
        ]);
      case '/api/v1/threads':
        return jsonResponse([
          for (final id in ['t0', 't1', 't2'])
            if (inbox.contains(id)) threadJson(id, 'Subject $id'),
        ]);
      case '/api/v1/mailboxes/empty':
        actions.add(jsonDecode(req.body) as Map<String, dynamic>);
        final more = inbox.length > 1;
        inbox.remove(inbox.first);
        return jsonResponse({'changed': 1, 'more': more, 'skipped': []});
      case '/api/v1/threads/actions':
        final body = jsonDecode(req.body) as Map<String, dynamic>;
        actions.add(body);
        final ids = (body['thread_ids'] as List).cast<String>();
        if (skipped.isNotEmpty) {
          return jsonResponse({'changed': 0, 'skipped': skipped});
        }
        if (body['op'] == 'inbox') {
          inbox.addAll(ids);
        } else if (body['mailbox_id'] == 'mb-red') {
          // Outlook category: the conversation stays where it is.
        } else {
          inbox.removeAll(ids);
        }
        return jsonResponse({
          'changed': ids.length,
          'skipped': [],
          if (body['op'] == 'move' && provider == 'imap')
            'undo': [
              for (final id in ids) ['m-$id', accountId, 'mb-in', 'mb-work'],
            ],
        });
      case '/api/v1/threads/restore':
        final body = jsonDecode(req.body) as Map<String, dynamic>;
        actions.add(body);
        inbox.add('t0');
        return jsonResponse({'changed': 1, 'left': []});
      case '/api/v1/threads/t0':
        return jsonResponse([
          {
            'id': 'm0',
            'account_id': accountId,
            'thread_id': 't0',
            'subject': 'Subject t0',
            'from_addr': 'alice@example.com',
            'from_name': 'Alice',
            'to_addrs': ['me@example.com'],
            'date': '2026-12-18T09:00:00Z',
            'snippet': 'hi',
            'is_seen': true,
            'mailboxes': ['INBOX'],
          },
        ]);
    }
    return jsonResponse({'error': 'not found'}, 404);
  }

  testWidgets('bulk archive removes the threads and Undo restores them', (
    tester,
  ) async {
    await pumpApp(tester, stored: loggedIn(), handler: route);
    expect(find.byType(ThreadTile), findsNWidgets(3));
    expect(find.byKey(const Key('bulkBar')), findsNothing);

    await tester.tap(find.byKey(const Key('select.t1')));
    await settle(tester, 4);
    expect(find.byKey(const Key('bulkBar')), findsOneWidget);
    expect(find.text('1 selected'), findsOneWidget);
    // While selecting, tapping a row ticks it instead of opening it.
    await tester.tap(find.text('Subject t2'));
    await settle(tester, 4);
    expect(find.text('2 selected'), findsOneWidget);

    await tester.tap(find.byKey(const Key('bulk.archive')));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 60));
    // The archived rows collapse in place before they go.
    expect(find.byType(ThreadTile), findsNWidgets(3));
    await settle(tester);
    expect(actions.single, {
      'thread_ids': ['t1', 't2'],
      'op': 'archive',
    });
    expect(find.byType(ThreadTile), findsOneWidget);
    expect(find.byKey(const Key('bulkBar')), findsNothing);
    expect(find.text('2 conversations archived'), findsOneWidget);

    await tester.tap(find.text('Undo'));
    await settle(tester);
    expect(actions.last['op'], 'inbox');
    expect(actions.last['thread_ids'], ['t1', 't2']);
    expect(find.byType(ThreadTile), findsNWidgets(3));
  });

  testWidgets('skipped accounts are explained and the thread comes back', (
    tester,
  ) async {
    skipped = [
      {'account_id': accountId, 'reason': 'no Archive folder'},
    ];
    await pumpApp(tester, stored: loggedIn(), handler: route);
    await tester.tap(find.byKey(const Key('select.t0')));
    await settle(tester, 4);
    await tester.tap(find.byKey(const Key('bulk.archive')));
    await settle(tester);
    expect(textContaining('Nothing changed'), findsWidgets);
    expect(textContaining('Work: no Archive folder'), findsWidgets);
    expect(find.text('Undo'), findsNothing);
    expect(find.byType(ThreadTile), findsNWidgets(3));
  });

  testWidgets('Move to… from the reading pane picks a folder and closes it', (
    tester,
  ) async {
    await pumpApp(tester, stored: loggedIn(), handler: route);
    await tester.tap(find.text('Subject t0'));
    await settle(tester);
    expect(find.byKey(const Key('action.move')), findsOneWidget);

    await tester.tap(find.byKey(const Key('action.move')));
    await settle(tester);
    // Inbox and custom folders only; trash/all have their own actions.
    expect(find.byKey(const Key('moveTarget.mb-in')), findsOneWidget);
    expect(find.byKey(const Key('moveTarget.mb-trash')), findsNothing);
    expect(find.byKey(const Key('moveTarget.mb-all')), findsNothing);
    await tester.tap(find.byKey(const Key('moveTarget.mb-work')));
    await settle(tester);

    expect(actions.single, {
      'thread_ids': ['t0'],
      'op': 'move',
      'mailbox_id': 'mb-work',
    });
    expect(find.text('Conversation moved to Work'), findsOneWidget);
    expect(find.byKey(const Key('action.move')), findsNothing);
    expect(find.byType(ThreadTile), findsNWidgets(2));

    await tester.tap(find.text('Undo'));
    await settle(tester);
    expect(actions.last, {
      'moves': [
        ['m-t0', accountId, 'mb-in', 'mb-work'],
      ],
    });
    expect(find.byType(ThreadTile), findsNWidgets(3));
  });

  Future<void> openTrash(WidgetTester tester) async {
    await pumpApp(tester, stored: loggedIn(), handler: route);
    ProviderScope.containerOf(tester.element(find.byType(ThreadList)))
        .read(selectedViewProvider.notifier)
        .selectFolder(Folder.trash);
    await settle(tester);
  }

  testWidgets('deleting for good asks first', (tester) async {
    await openTrash(tester);
    await tester.tap(find.byKey(const Key('select.t1')));
    await settle(tester, 4);
    await tester.tap(find.byKey(const Key('bulk.destroy')));
    await settle(tester);
    await tester.tap(find.text('Cancel'));
    await settle(tester);
    expect(actions, isEmpty);
    await tester.tap(find.byKey(const Key('bulk.destroy')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('destroy.confirm')));
    await settle(tester);
    expect(actions.single, {
      'thread_ids': ['t1'],
      'op': 'destroy',
    });
    expect(find.text('Conversation deleted for good'), findsOneWidget);
    expect(find.text('Undo'), findsNothing);
  });

  testWidgets('Empty Trash goes on until nothing is left', (tester) async {
    await openTrash(tester);
    await tester.tap(find.byKey(const Key('folder.empty')));
    await settle(tester);
    expect(actions, isEmpty);
    await tester.tap(find.byKey(const Key('destroy.confirm')));
    await settle(tester);
    expect(actions, hasLength(3));
    expect(actions.first, {'role': 'trash'});
    expect(find.text('Trash emptied'), findsOneWidget);
    expect(find.byKey(const Key('folder.empty')), findsNothing);
  });

  testWidgets('Gmail empties its Trash itself', (tester) async {
    provider = 'gmail';
    await openTrash(tester);
    expect(find.byKey(const Key('folder.empty')), findsNothing);
  });

  testWidgets('swiping a row archives it', (tester) async {
    await pumpApp(tester, stored: loggedIn(), handler: route);
    await tester.drag(find.text('Subject t1'), const Offset(-600, 0));
    await settle(tester);
    expect(actions.single, {
      'thread_ids': ['t1'],
      'op': 'archive',
    });
    expect(find.text('Subject t1'), findsNothing);
    expect(find.text('Conversation archived'), findsOneWidget);
  });

  testWidgets('custom folders are listed in the drawer and open by id', (
    tester,
  ) async {
    final reqs = <http.Request>[];
    await pumpApp(tester, stored: loggedIn(), handler: route, requests: reqs);
    // Only custom folders get their own entry.
    expect(find.byKey(const Key('drawer.mailbox.mb-work')), findsOneWidget);
    expect(find.byKey(const Key('drawer.mailbox.mb-trash')), findsNothing);

    await tester.tap(find.byKey(const Key('drawer.mailbox.mb-work')));
    await settle(tester);
    final list = reqs.lastWhere((r) => r.url.path == '/api/v1/threads');
    expect(list.url.queryParameters['mailbox_id'], 'mb-work');
    expect(list.url.queryParameters.containsKey('role'), isFalse);
    expect(
      tester.widget<Text>(find.byKey(const Key('list.title'))).data,
      'Work',
    );
    // A folder offers delete and spam, not archive.
    await tester.tap(find.byKey(const Key('select.t0')));
    await settle(tester, 4);
    expect(find.byKey(const Key('bulk.trash')), findsOneWidget);
    expect(find.byKey(const Key('bulk.archive')), findsNothing);
    // An IMAP folder is not a label.
    expect(find.byKey(const Key('bulk.unlabel')), findsNothing);
  });

  testWidgets(
    'Outlook categories: Move adds one in place, a label view removes it',
    (tester) async {
      provider = 'graph';
      await pumpApp(tester, stored: loggedIn(), handler: route);
      await tester.tap(find.text('Subject t0'));
      await settle(tester);
      expect(find.byKey(const Key('action.unlabel')), findsNothing);
      await tester.tap(find.byKey(const Key('action.move')));
      await settle(tester);
      await tester.tap(find.byKey(const Key('moveTarget.mb-red')));
      await settle(tester);
      expect(actions.single, {
        'thread_ids': ['t0'],
        'op': 'move',
        'mailbox_id': 'mb-red',
      });
      expect(find.text('Label Red added'), findsOneWidget);
      // Still in the inbox.
      expect(find.byType(ThreadTile), findsNWidgets(3));

      await tester.tap(find.byKey(const Key('drawer.mailbox.mb-red')));
      await settle(tester);
      await tester.tap(find.byKey(const Key('select.t1')));
      await settle(tester, 4);
      await tester.tap(find.byKey(const Key('bulk.unlabel')));
      await settle(tester);
      expect(actions.last, {
        'thread_ids': ['t1'],
        'op': 'unlabel',
        'mailbox_id': 'mb-red',
      });
      expect(find.text('Label Red removed'), findsOneWidget);
      await tester.tap(find.text('Undo'));
      await settle(tester);
      expect(actions.last, {
        'thread_ids': ['t1'],
        'op': 'move',
        'mailbox_id': 'mb-red',
      });
    },
  );
}
