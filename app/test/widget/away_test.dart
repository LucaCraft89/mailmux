import 'dart:async';
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/settings/away_screen.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  Map<String, dynamic>? stored;
  Map<String, dynamic>? sent;

  Future<void> open(WidgetTester tester, Widget page) async {
    sent = null;
    await pumpApp(
      tester,
      size: const Size(390, 1200),
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: (http.Request req) {
        if (req.url.path == '/api/v1/away') {
          if (req.method == 'PUT') {
            sent = jsonDecode(req.body) as Map<String, dynamic>;
            stored = {...?sent, 'active': sent!['enabled']};
          }
          return http.Response(jsonEncode(stored), 200);
        }
        return switch (req.url.path) {
          '/api/v1/setup' => jsonResponse({'needs_setup': false}),
          '/api/v1/auth/me' => jsonResponse(meJson()),
          '/api/v1/accounts' => jsonResponse([
            {
              ...accountJson(),
              'aliases': ['shop@example.com', 'club@example.com'],
            },
          ]),
          '/api/v1/tabs' => jsonResponse({
            'tabs': <Object>[],
            'senders': <Object>[],
            'quiet': <Object>[],
          }),
          '/api/v1/mailboxes' => jsonResponse(<Object>[]),
          '/api/v1/threads' => jsonResponse(<Object>[]),
          '/api/v1/prefs' => jsonResponse({
            'revision': 1,
            'doc': <String, dynamic>{},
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

  testWidgets('it needs a text to be turned on, and covers the last day', (
    tester,
  ) async {
    stored = null;
    await open(tester, const AwayScreen());
    await tester.tap(find.byKey(const Key('away.on')));
    await settle(tester);
    final save = find.byKey(const Key('away.save'));
    expect(tester.widget<FilledButton>(save).onPressed, isNull);
    await tester.enterText(find.byKey(const Key('away.text')), 'Back soon');
    await settle(tester);
    await tester.tap(save);
    await settle(tester);

    final now = DateTime.now();
    final starts = DateTime.parse(sent!['starts'] as String).toLocal();
    final ends = DateTime.parse(sent!['ends'] as String).toLocal();
    expect(starts, DateTime(now.year, now.month, now.day));
    expect(ends, DateTime(now.year, now.month, now.day + 8));
    expect(sent!['subject'], 'Out of office');
    expect(sent!['accounts'], [accountId]);
    expect(sent!['enabled'], isTrue);
    expect(find.text('Automatic replies are set'), findsWidgets);
  });

  testWidgets('only some addresses answer', (tester) async {
    stored = null;
    await open(tester, const AwayScreen());
    Future<void> tap(String key) async {
      await tester.ensureVisible(find.byKey(Key(key)));
      await settle(tester);
      await tester.tap(find.byKey(Key(key)));
      await settle(tester);
    }

    await tap('away.address.shop@example.com');
    await tap('away.save');
    expect(sent!['accounts'], isEmpty);
    expect(sent!['addresses'], [
      {'account_id': accountId, 'address': 'me@example.com'},
      {'account_id': accountId, 'address': 'club@example.com'},
    ]);

    // And back: all of them are the account.
    await open(tester, const AwayScreen());
    final shop = find.byKey(const Key('away.address.shop@example.com'));
    await tester.ensureVisible(shop);
    expect(tester.widget<CheckboxListTile>(shop).value, isFalse);
    await tap('away.address.shop@example.com');
    await tap('away.save');
    expect(sent!['accounts'], [accountId]);
    expect(sent!['addresses'], isEmpty);
  });

  testWidgets('one that is over starts off, with its text and new dates', (
    tester,
  ) async {
    stored = {
      'enabled': true,
      'active': false,
      'starts': '2020-01-01T00:00:00Z',
      'ends': '2020-01-05T00:00:00Z',
      'subject': 'Away',
      'text': 'On holiday',
      'accounts': [accountId],
      'known_only': true,
      'answered': 1,
      'answered_who': ['anna@x.example'],
    };
    await open(tester, const AwayScreen());
    expect(
      tester.widget<SwitchListTile>(find.byKey(const Key('away.on'))).value,
      isFalse,
    );
    expect(find.text('On holiday'), findsOneWidget);
    expect(find.textContaining('2020'), findsNothing);
    await tester.tap(find.text('1 person got your reply'));
    await settle(tester);
    expect(find.text('anna@x.example'), findsOneWidget);
  });

  testWidgets('Settings says until when it is on', (tester) async {
    final last = DateTime.now().add(const Duration(days: 3));
    stored = {
      'enabled': true,
      'active': true,
      'starts': '2020-01-01T00:00:00Z',
      'ends': DateTime(
        last.year,
        last.month,
        last.day + 1,
      ).toUtc().toIso8601String(),
      'subject': 'Away',
      'text': 'x',
      'accounts': [accountId],
    };
    await open(tester, const Scaffold(body: AwayTile()));
    expect(find.textContaining('On until'), findsOneWidget);
    expect(find.textContaining(' ${last.day}'), findsOneWidget);
  });
}
