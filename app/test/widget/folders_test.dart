import 'dart:async';
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/features/accounts/folders.dart';
import 'package:mailmux/features/mail/thread_actions.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<Map<String, Object>> boxes;
  late List<String> calls;

  Map<String, Object> box(String id, String name, [String role = 'custom']) => {
    'id': id,
    'account_id': accountId,
    'remote_id': name,
    'name': name,
    'role': role,
    'selectable': true,
  };

  Future<void> start(WidgetTester tester) async {
    calls = [];
    boxes = [box('b0', 'INBOX', 'inbox'), box('b1', 'Work'), box('b2', 'Full')];
    await pumpApp(
      tester,
      size: const Size(390, 844),
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: (http.Request req) {
        final path = req.url.path.replaceFirst('/api/v1', '');
        if (req.method != 'GET' && RegExp('folders|mailboxes').hasMatch(path)) {
          calls.add('${req.method} $path ${req.body}');
        }
        if (path == '/accounts/$accountId/folders') {
          final name = (jsonDecode(req.body) as Map)['name'] as String;
          if (name == 'Work') {
            return jsonResponse({'error': 'folder_exists'}, 409);
          }
          boxes.add(box('b9', name));
          return jsonResponse(boxes.last);
        }
        if (path.startsWith('/mailboxes/')) {
          final id = path.split('/').last;
          if (req.method == 'DELETE') {
            if (id == 'b2') {
              return jsonResponse({'error': 'folder_not_empty'}, 409);
            }
            boxes.removeWhere((b) => b['id'] == id);
            return jsonResponse({'ok': true});
          }
          final b = boxes.firstWhere((b) => b['id'] == id);
          b['name'] = (jsonDecode(req.body) as Map)['name'] as String;
          return jsonResponse(b);
        }
        return switch (path) {
          '/setup' => jsonResponse({'needs_setup': false}),
          '/auth/me' => jsonResponse(meJson()),
          '/accounts' => jsonResponse([accountJson()]),
          '/mailboxes' => jsonResponse(boxes),
          '/threads' => jsonResponse(<Object>[]),
          _ => jsonResponse({'error': 'not found'}, 404),
        };
      },
    );
  }

  testWidgets('folders are made, renamed and deleted', (tester) async {
    await start(tester);
    unawaited(
      Navigator.of(tester.element(find.byType(Scaffold).first)).push(
        MaterialPageRoute<void>(
          builder: (_) => FoldersScreen(Account.fromJson(accountJson())),
        ),
      ),
    );
    await settle(tester);
    expect(find.text('INBOX'), findsNothing);

    await tester.tap(find.byKey(const Key('folders.new')));
    await settle(tester);
    await tester.enterText(find.byKey(const Key('folder.name')), 'Work');
    await tester.tap(find.byKey(const Key('folder.parent')));
    await settle(tester);
    await tester.tap(find.text('Full').last);
    await settle(tester);
    await tester.tap(find.byKey(const Key('folder.save')));
    await settle(tester);
    expect(
      find.text('There is already a folder with this name'),
      findsOneWidget,
    );
    await tester.enterText(find.byKey(const Key('folder.name')), 'New one');
    await settle(tester);
    await tester.tap(find.byKey(const Key('folder.save')));
    await settle(tester);
    expect(calls.last, contains('{"name":"New one","parent_id":"b2"}'));
    expect(find.byKey(const Key('folders.row.b9')), findsOneWidget);

    await tester.tap(find.byKey(const Key('folders.row.b1')));
    await settle(tester);
    await tester.enterText(find.byKey(const Key('folder.name')), 'Job');
    await settle(tester);
    await tester.tap(find.byKey(const Key('folder.save')));
    await settle(tester);
    expect(calls.last, 'PUT /mailboxes/b1 {"name":"Job"}');
    expect(find.text('Job'), findsOneWidget);

    for (final (id, left) in [('b2', findsOneWidget), ('b1', findsNothing)]) {
      await tester.tap(find.byKey(Key('folders.delete.$id')));
      await settle(tester);
      await tester.tap(find.byKey(const Key('folder.delete.confirm')));
      await settle(tester);
      expect(find.byKey(Key('folders.row.$id')), left);
    }
    expect(textContaining('There is still mail'), findsWidgets);
    await settle(tester, 200);
  });

  testWidgets('mail is moved to a folder made on the way', (tester) async {
    await start(tester);
    Mailbox? to;
    unawaited(
      pickMoveTarget(
        tester.element(find.byType(Scaffold).first),
        accountIds: {accountId},
      ).then((m) => to = m),
    );
    await settle(tester);
    await tester.tap(find.byKey(const Key('moveTarget.new')));
    await settle(tester);
    await tester.enterText(find.byKey(const Key('folder.name')), 'Trips');
    await settle(tester);
    await tester.tap(find.byKey(const Key('folder.save')));
    await settle(tester);
    expect(to?.id, 'b9');
  });
}
