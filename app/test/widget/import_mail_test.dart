import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/features/accounts/import_mail.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<String> got;
  late int synced;

  Future<void> run(
    WidgetTester tester,
    String file,
    http.Response Function(String body) answer,
  ) async {
    got = [];
    synced = 0;
    final all = utf8.encode(file);
    await pumpApp(
      tester,
      size: const Size(390, 844),
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      overrides: [
        mailFilePickerProvider.overrideWithValue(
          () async => [
            MailFile(
              'old.mbox',
              all.length,
              (a, b) async => Uint8List.sublistView(all, a, b),
            ),
          ],
        ),
        importWaitsProvider.overrideWithValue(const [Duration.zero]),
      ],
      handler: (http.Request req) {
        final path = req.url.path;
        if (path.endsWith('/import')) {
          expect(req.url.queryParameters['mailbox_id'], 'b2');
          got.add(req.body);
          return answer(req.body);
        }
        if (path.endsWith('/sync')) synced++;
        Map<String, Object> box(String id, String role) => {
          'id': id,
          'account_id': accountId,
          'remote_id': id,
          'name': role,
          'role': role,
          'selectable': true,
        };
        return switch (path) {
          '/api/v1/setup' => jsonResponse({'needs_setup': false}),
          '/api/v1/auth/me' => jsonResponse(meJson()),
          '/api/v1/accounts' => jsonResponse([accountJson()]),
          '/api/v1/mailboxes' => jsonResponse([
            box('b1', 'inbox'),
            box('b2', 'archive'),
          ]),
          '/api/v1/threads' => jsonResponse(<Object>[]),
          _ => jsonResponse({'error': 'not found'}, 404),
        };
      },
    );
    unawaited(
      importMail(
        tester.element(find.byType(Scaffold).first),
        Account.fromJson(accountJson()),
      ),
    );
    await settle(tester);
    await tester.tap(find.byKey(const Key('import.start')));
    await settle(tester);
    await settle(tester);
  }

  String mail(String subject) =>
      'From - Thu Dec 24 21:00:00 2026\nSubject: $subject\n\nx\n\n';
  String result(WidgetTester tester) =>
      tester.widget<Text>(find.byKey(const Key('import.result'))).data!;

  testWidgets('adds the mail of a file and tells what became of it', (
    tester,
  ) async {
    var away = true;
    await run(tester, ['new', 'there', 'bad', 'late'].map(mail).join(), (b) {
      if (b.contains('bad')) return jsonResponse({'error': 'refused: x'}, 400);
      if (b.contains('late') && away) {
        away = false;
        return jsonResponse({'error': 'timeout'}, 502);
      }
      return jsonResponse({
        'result': b.contains('there') ? 'present' : 'added',
      });
    });
    expect(got, hasLength(5));
    expect(got.first, mail('new'));
    expect(
      result(tester),
      '2 messages added\n1 was already there\n1 could not be added',
    );
    expect(synced, 1);
  });

  testWidgets('says when it broke off', (tester) async {
    await run(tester, mail('a') + mail('b') + mail('c'), (b) {
      return b.contains(' b\n')
          ? jsonResponse({'error': 'timeout'}, 502)
          : jsonResponse({'result': 'added'});
    });
    expect(got, hasLength(3));
    expect(result(tester), '1 message added');
    expect(find.textContaining('nothing is added twice'), findsOneWidget);
  });

  testWidgets('says when an account takes no mail', (tester) async {
    await run(
      tester,
      mail('a') + mail('b'),
      (_) => jsonResponse({'error': 'import_unsupported'}, 400),
    );
    expect(got, hasLength(1));
    expect(
      find.textContaining('IMAP, Gmail, JMAP and Exchange'),
      findsOneWidget,
    );
  });

  testWidgets('says when a file has no mail', (tester) async {
    await run(
      tester,
      'PK zip',
      (_) => jsonResponse({'error': 'not_mail'}, 400),
    );
    expect(find.text('There is no mail in this file'), findsOneWidget);
    expect(synced, 0);
  });
}
