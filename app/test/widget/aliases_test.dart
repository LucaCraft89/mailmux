import 'dart:async';
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/accounts/accounts_screen.dart';
import 'package:mailmux/features/compose/compose_draft.dart';
import 'package:mailmux/features/compose/compose_screen.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<String> aliases;
  var names = <String, String>{};
  Map<String, dynamic>? sent;

  Future<void> open(WidgetTester tester, Widget page) async {
    sent = null;
    await pumpApp(
      tester,
      size: const Size(390, 1000),
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: (http.Request req) {
        final account = {
          ...accountJson(),
          'aliases': aliases,
          'alias_names': names,
        };
        final path = req.url.path;
        if (path.endsWith('/aliases')) {
          if (req.method == 'GET') {
            return jsonResponse({
              'found': ['info@x.example', 'shop@x.example'],
            });
          }
          sent = jsonDecode(req.body) as Map<String, dynamic>;
          if ((sent!['aliases'] as List).contains('taken@x.example')) {
            return jsonResponse({'error': 'alias_taken'}, 400);
          }
          aliases = (sent!['aliases'] as List).cast<String>();
          return jsonResponse({...account, 'aliases': aliases});
        }
        if (path == '/api/v1/send') {
          sent = jsonDecode(req.body) as Map<String, dynamic>;
          return jsonResponse({'ok': true});
        }
        return switch (path) {
          '/api/v1/setup' => jsonResponse({'needs_setup': false}),
          '/api/v1/auth/me' => jsonResponse(meJson()),
          '/api/v1/accounts' => jsonResponse([account]),
          '/api/v1/calendar' => jsonResponse({
            'kind': 'google',
            'url': 'https://calendar.example/',
            'username': 'me@x.example',
            'calendars': <Object>[],
            'calendar': '',
            'auto': false,
          }),
          '/api/v1/mailboxes' => jsonResponse(<Object>[]),
          '/api/v1/threads' => jsonResponse(<Object>[]),
          '/api/v1/prefs' => jsonResponse({
            'revision': 1,
            'doc': {
              'signatures': {
                accountId: {'text': 'Write to {email}'},
              },
            },
          }),
          _ => jsonResponse({'error': 'not found'}, 404),
        };
      },
    );
    unawaited(
      Navigator.of(tester.element(find.byType(Scaffold).first))
          .push(MaterialPageRoute<void>(builder: (_) => page)),
    );
    await settle(tester);
  }

  testWidgets('a mail is written from another address of the account', (
    tester,
  ) async {
    aliases = ['shop@x.example', 'luca@x.example'];
    await open(
      tester,
      const ComposeScreen(
        draft: ComposeDraft(
          accountId: accountId,
          from: 'shop@x.example',
          to: ['a@y.example'],
          subject: 'Hi',
        ),
      ),
    );
    expect(find.textContaining('shop@x.example'), findsWidgets);
    expect(find.textContaining('Write to shop@x.example'), findsOneWidget);
    await tester.tap(find.byKey(const Key('compose.from')));
    await settle(tester);
    await tester.tap(find.textContaining('luca@x.example').last);
    await settle(tester);
    expect(find.textContaining('Write to luca@x.example'), findsOneWidget);
    await tester.tap(find.byKey(const Key('compose.send')));
    await settle(tester);
    expect(sent!['account_id'], accountId);
    expect(sent!['from'], 'luca@x.example');
  });

  testWidgets('each address shows with the name it sends with', (tester) async {
    aliases = ['admin@x.example', 'info@x.example'];
    names = {'admin@x.example': 'Admin'};
    addTearDown(() => names = {});
    await open(
      tester,
      const ComposeScreen(
        draft: ComposeDraft(accountId: accountId, from: 'admin@x.example'),
      ),
    );
    expect(find.text('Admin <admin@x.example>'), findsOneWidget);
    await tester.tap(find.byKey(const Key('compose.from')));
    await settle(tester);
    expect(find.text('Admin'), findsOneWidget);
    expect(find.text('<admin@x.example>'), findsOneWidget);
  });

  testWidgets('names are kept when the addresses are edited', (tester) async {
    aliases = ['admin@x.example'];
    names = {'admin@x.example': 'The Admin'};
    addTearDown(() => names = {});
    await open(tester, const AccountsScreen());
    await tester.tap(find.byType(PopupMenuButton<String>).last);
    await settle(tester);
    await tester.tap(find.text('Other addresses'));
    await settle(tester);
    await tester.tap(find.text('info@x.example'));
    await tester.tap(find.byKey(const Key('aliases.save')));
    await settle(tester);
    expect(sent!['aliases'], ['The Admin <admin@x.example>', 'info@x.example']);
  });

  testWidgets('an address taken off since is not written from', (tester) async {
    aliases = [];
    await open(
      tester,
      const ComposeScreen(
        draft: ComposeDraft(
          accountId: accountId,
          from: 'old@x.example',
          to: ['a@y.example'],
          subject: 'Hi',
        ),
      ),
    );
    await tester.tap(find.byKey(const Key('compose.send')));
    await settle(tester);
    expect(sent, isNot(contains('from')));
  });

  testWidgets('the accounts show the calendar', (tester) async {
    aliases = [];
    await open(tester, const AccountsScreen());
    expect(find.text('Google Calendar · me@x.example'), findsOneWidget);
    await tester.tap(find.byKey(const Key('accounts.calendar')));
    await settle(tester);
    expect(find.byKey(const Key('calendar.disconnect')), findsOneWidget);
  });

  testWidgets('addresses are added to an account', (tester) async {
    aliases = [];
    await open(tester, const AccountsScreen());
    await tester.tap(find.byType(PopupMenuButton<String>).last);
    await settle(tester);
    await tester.tap(find.text('Other addresses'));
    await settle(tester);
    Finder address(int i) => find.byKey(Key('aliases.address.$i'));
    final add = find.byKey(const Key('aliases.add'));
    final save = find.byKey(const Key('aliases.save'));
    await tester.enterText(address(0), 'shop@x.example');
    await tester.tap(add);
    await settle(tester);
    await tester.enterText(address(1), 'nonsense');
    await tester.tap(save);
    await settle(tester);
    expect(find.text('nonsense is not an email address'), findsOneWidget);
    expect(sent, isNull);
    await tester.enterText(address(1), 'taken@x.example');
    await settle(tester);
    expect(find.text('nonsense is not an email address'), findsNothing);
    await tester.tap(save);
    await settle(tester);
    expect(find.textContaining('another of your accounts'), findsOneWidget);
    await tester.tap(find.byKey(const Key('aliases.remove.1')));
    await settle(tester);
    // It is in the list: no longer among those found.
    expect(find.byType(ActionChip), findsOneWidget);
    await tester.tap(find.text('info@x.example'));
    await settle(tester);
    expect(find.byType(ActionChip), findsNothing);
    // An empty one is left out.
    await tester.tap(add);
    await settle(tester);
    await tester.tap(save);
    await settle(tester);
    expect(sent!['aliases'], ['shop@x.example', 'info@x.example']);
    expect(find.text('Also shop@x.example, info@x.example'), findsOneWidget);
  });

  testWidgets('a pasted name and address go to their fields', (tester) async {
    aliases = [];
    await open(tester, const AccountsScreen());
    await tester.tap(find.byType(PopupMenuButton<String>).last);
    await settle(tester);
    await tester.tap(find.text('Other addresses'));
    await settle(tester);
    Finder at(String what, int i) => find.byKey(Key('aliases.$what.$i'));
    String text(Finder f) => tester.widget<TextField>(f).controller!.text;
    await tester.enterText(
      at('address', 0),
      '"Fairs, Events & Co"\n<Fairs@x.example>',
    );
    await settle(tester);
    expect(text(at('name', 0)), 'Fairs, Events & Co');
    expect(text(at('address', 0)), 'Fairs@x.example');
    await tester.tap(find.byKey(const Key('aliases.add')));
    await settle(tester);
    await tester.enterText(at('name', 1), 'Pasted here <c@x.example>');
    await settle(tester);
    expect(text(at('address', 1)), 'c@x.example');
    await tester.enterText(at('address', 1), '');
    await tester.enterText(at('name', 1), 'Città "50€" <x>');
    await tester.tap(find.byKey(const Key('aliases.save')));
    await settle(tester);
    expect(find.text('The address is missing'), findsOneWidget);
    await tester.enterText(at('address', 1), 'b@x.example');
    await tester.tap(find.byKey(const Key('aliases.save')));
    await settle(tester);
    expect(sent!['aliases'], [
      'Fairs, Events & Co <fairs@x.example>',
      'Città  50€   x <b@x.example>',
    ]);
  });
}
