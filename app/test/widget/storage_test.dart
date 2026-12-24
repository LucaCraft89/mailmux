import 'dart:async';
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/mail/storage.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  testWidgets('shows what is large and deletes it', (tester) async {
    Object? sent;
    Map<String, Object> thread(String id, int bytes) => {
      'thread_id': id,
      'subject': 'Subject $id',
      'from': 'Rita',
      'date': '2026-12-01T10:00:00Z',
      'account_ids': [accountId],
      'messages': 1,
      'bytes': bytes,
    };
    Map<String, Object> folder(String id, String role, int bytes) => {
      'mailbox_id': id,
      'role': role,
      'name': 'Name $id',
      'messages': 2,
      'bytes': bytes,
    };
    await pumpApp(
      tester,
      size: const Size(390, 1200),
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: (http.Request req) {
        final path = req.url.path.replaceFirst('/api/v1', '');
        if (path == '/threads/actions') {
          sent = jsonDecode(req.body);
          return jsonResponse({'changed': 2, 'skipped': <Object>[]});
        }
        return switch (path) {
          '/setup' => jsonResponse({'needs_setup': false}),
          '/auth/me' => jsonResponse(meJson()),
          '/accounts' => jsonResponse([accountJson()]),
          '/mailboxes' || '/threads' => jsonResponse(<Object>[]),
          '/accounts/$accountId/quota' => jsonResponse({
            'quota': {'used': 3 << 30, 'limit': 5 << 30},
          }),
          '/storage' => jsonResponse({
            'accounts': [
              {
                'account_id': accountId,
                'messages': 9,
                'bytes': 90 << 20,
                'folders': [
                  folder('a', 'inbox', 50 << 20),
                  folder('b', 'custom', 40 << 20),
                ],
              },
            ],
            'largest': [
              if (sent == null) thread('t1', 30 << 20),
              if (sent == null) thread('t2', 20 << 20),
              thread('t3', 10 << 20),
            ],
          }),
          _ => jsonResponse({'error': 'not found'}, 404),
        };
      },
    );
    unawaited(
      Navigator.of(tester.element(find.byType(Scaffold).first))
          .push(MaterialPageRoute<void>(builder: (_) => const StorageScreen())),
    );
    await settle(tester);
    expect(find.text('3.0 GB of 5.0 GB used'), findsOneWidget);
    expect(find.text('9 messages, 90.0 MB'), findsOneWidget);
    expect(find.text('Name b'), findsOneWidget);
    expect(find.byKey(const Key('storage.delete')), findsNothing);

    for (final id in ['t1', 't2']) {
      await tester.tap(
        find.descendant(
          of: find.byKey(Key('storage.thread.$id')),
          matching: find.byType(Checkbox),
        ),
      );
      await settle(tester);
    }
    expect(find.text('Delete 2 (50.0 MB)'), findsOneWidget);
    await tester.tap(find.byKey(const Key('storage.delete')));
    await settle(tester);
    expect(sent, {
      'thread_ids': ['t1', 't2'],
      'op': 'trash',
    });
    expect(find.byKey(const Key('storage.thread.t1')), findsNothing);
    expect(find.byKey(const Key('storage.thread.t3')), findsOneWidget);
    expect(find.byKey(const Key('storage.delete')), findsNothing);
  });
}
