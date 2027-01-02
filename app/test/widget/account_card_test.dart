import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/accounts/accounts_screen.dart';
import 'package:mailmux/features/shell/home_shell.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late bool on;
  late String role;
  late int spam;
  late String provider;
  Object? sent;
  Map<String, Object> missing = {};

  Map<String, dynamic> status() => {
    'spam': spam,
    'other': 80,
    'spam_needed': 20,
    'other_needed': 50,
    'ready': spam >= 20,
  };

  http.Response route(http.Request req) => switch (req.url.path) {
    '/api/v1/setup' => jsonResponse({'needs_setup': false}),
    '/api/v1/auth/me' => jsonResponse(meJson()),
    '/api/v1/accounts' => jsonResponse([
      {
        ...accountJson(),
        'provider': provider,
        'spam_filter': on,
        'missing': missing,
      },
    ]),
    '/api/v1/mailboxes' => jsonResponse([
      {
        'id': 'mb1',
        'account_id': accountId,
        'remote_id': 'Junk',
        'name': 'Junk',
        'role': role,
        'selectable': true,
      },
    ]),
    '/api/v1/rules' => jsonResponse([
      for (final (i, a) in [accountId, null].indexed)
        {
          'id': 'r$i',
          'name': 'R$i',
          'enabled': true,
          'query': 'x',
          'account_id': a,
          'actions': [
            {'type': 'star'},
          ],
        },
    ]),
    '/api/v1/outbox' => jsonResponse([
      for (final a in [accountId, accountId, 'other'])
        {
          'id': 'o$a',
          'account_id': a,
          'to': ['bea@friends.example'],
          'subject': 'Hi',
          'send_at': '2030-01-01T09:00:00Z',
          'status': 'queued',
          'attempts': 0,
        },
    ]),
    '/api/v1/threads' => jsonResponse([]),
    '/api/v1/spam-filter' => jsonResponse(status()),
    '/api/v1/accounts/$accountId/export' => () {
      sent = jsonDecode(req.body);
      return jsonResponse({'ticket': 'x', 'messages': 0});
    }(),
    '/api/v1/accounts/$accountId/spam-filter' => () {
      sent = jsonDecode(req.body);
      on = (sent! as Map)['enabled'] as bool;
      return jsonResponse(status());
    }(),
    _ => jsonResponse({'error': 'not found'}, 404),
  };

  setUp(() {
    on = false;
    role = 'spam';
    spam = 12;
    provider = 'imap';
    sent = null;
    missing = {};
  });

  Future<void> show(WidgetTester tester) async {
    Navigator.of(tester.element(find.byType(HomeShell)))
        .push(MaterialPageRoute<void>(builder: (_) => const AccountsScreen()));
    await settle(tester);
  }

  Future<void> open(WidgetTester tester) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
    );
    await show(tester);
  }

  final tile = find.byKey(const Key('account.$accountId.spamFilter'));

  testWidgets('switching it on shows how far it has learned', (tester) async {
    await open(tester);
    await tester.tap(tile);
    await settle(tester);
    expect(sent, {'enabled': true});
    expect(find.textContaining('12 of 20 spam messages'), findsOneWidget);
  });

  testWidgets('POP3 accounts have it too', (tester) async {
    provider = 'pop3';
    await open(tester);
    expect(tile, findsOneWidget);
  });

  testWidgets('it says when it is working', (tester) async {
    on = true;
    spam = 30;
    await open(tester);
    expect(
      find.text('On. Learned from 30 spam messages and 80 others'),
      findsOneWidget,
    );
  });

  testWidgets('it says what the mail server does not hand over', (
    tester,
  ) async {
    await open(tester);
    expect(textContaining('missing here'), findsNothing);
    missing = {
      'messages': 2,
      'folders': ['Old, 2019', 'Shared'],
    };
    await tester.pageBack();
    await settle(tester);
    // News is looked for each time the page opens.
    await show(tester);
    expect(textContaining('2 messages are missing here'), findsWidgets);
    expect(textContaining('missing here: Old, 2019, Shared'), findsWidgets);
  });

  testWidgets('removing an account says what goes with it', (tester) async {
    Future<void> ask() async {
      await tester.tap(
        find.descendant(
          of: find.byKey(const Key('account.$accountId')),
          matching: find.byIcon(Icons.more_vert),
        ),
      );
      await settle(tester);
      await tester.tap(find.text('Delete').last);
      await settle(tester);
    }

    await open(tester);
    await ask();
    expect(textContaining('Mail stays at the provider'), findsWidgets);
    expect(textContaining('2 messages from this account wait'), findsWidgets);
    expect(
      textContaining('A rule that is only for this account'),
      findsWidgets,
    );
    expect(find.byKey(const Key('account.delete.export')), findsNothing);

    await tester.pumpWidget(const SizedBox());
    provider = 'pop3';
    await open(tester);
    await ask();
    expect(textContaining('Mail stays at the provider'), findsNothing);
    await tester.tap(find.byKey(const Key('account.delete.export')));
    await settle(tester);
    expect(textContaining('You get one mbox file'), findsWidgets);
  });

  testWidgets('no switch without a Spam folder', (tester) async {
    role = 'custom';
    await open(tester);
    expect(tile, findsNothing);
  });

  testWidgets('one folder can be exported', (tester) async {
    await open(tester);
    await tester.tap(find.byIcon(Icons.more_vert).last);
    await settle(tester);
    await tester.tap(find.text('Export mail'));
    await settle(tester);
    expect(find.textContaining('It is not encrypted'), findsOneWidget);
    await tester.tap(find.byKey(const Key('export.folder')));
    await settle(tester);
    await tester.tap(find.text('Junk').last);
    await settle(tester);
    await tester.tap(find.byKey(const Key('export.start')));
    await settle(tester);
    expect(sent, {'mailbox_id': 'mb1'});
    expect(find.text('There is no mail to export'), findsWidgets);
    expect(find.byKey(const Key('export.start')), findsNothing);
  });
}
