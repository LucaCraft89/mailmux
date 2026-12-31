import 'dart:async';
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:intl/date_symbol_data_local.dart';
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/features/compose/compose_draft.dart';
import 'package:mailmux/features/compose/compose_screen.dart';
import 'package:mailmux/features/compose/outgoing.dart';
import 'package:mailmux/features/compose/signature.dart';
import 'package:mailmux/features/settings/signatures_screen.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  const quote = '\n\nOn Friday, Bob wrote:\n> hi\n';

  test('the "-- " line stays a line', () {
    final block = signatureBlock(
      '**Luca**\nTurin',
      BodyFormat.markdown,
      aboveQuote: false,
    );
    expect(block, '\n\n-- \n**Luca**\nTurin\n');
    final out = renderOutgoing('Bye\n-- \n**Luca**', BodyFormat.markdown, []);
    expect(out.html, isNot(contains('<h2')));
    expect(out.html, contains('--'));
    expect(out.html, isNot(contains(r'\')));
    expect(out.html, contains('<strong>Luca</strong>'));
    expect(out.text, 'Bye\n-- \n**Luca**');
    expect(
      signatureBlock('**Luca**', BodyFormat.html, aboveQuote: true),
      contains('<strong>Luca</strong>'),
    );
    expect(signatureBlock(' \n', BodyFormat.plain, aboveQuote: true), '');
  });

  test('fills in the name, address and date, and nothing else', () async {
    await initializeDateFormatting('en');
    expect(
      fillSignature(
        '{name} {email} {date} {phone}',
        account: Account.fromJson(accountJson()),
        userName: 'Me',
        locale: 'en',
        now: DateTime(2026, 12, 24),
      ),
      'Work me@example.com December 24, 2026 {phone}',
    );
  });

  final writes = <http.Request>[];
  final accounts = [
    accountJson(),
    {...accountJson(), 'id': 'a2', 'email': 'two@example.com'},
  ];
  final signatures = {
    'signatures': {
      accountId: {'text': 'Luca\n{email}'},
      'a2': {'text': 'Second', 'reply': 'Second, short'},
    },
  };

  Future<void> pump(
    WidgetTester tester, [
    ComposeDraft? draft,
    Map<String, Object?> signed = const {},
  ]) async {
    final doc = {
      'signatures': {...signatures['signatures']!, ...signed},
    };
    writes.clear();
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      initialPrefs: cachedPrefs(doc),
      handler: (req) {
        if (req.method != 'GET') writes.add(req);
        return switch ((req.method, req.url.path)) {
          (_, '/api/v1/setup') => jsonResponse({'needs_setup': false}),
          (_, '/api/v1/auth/me') => jsonResponse(meJson()),
          (_, '/api/v1/accounts') => jsonResponse(accounts),
          (_, '/api/v1/mailboxes') => jsonResponse(<Object>[]),
          (_, '/api/v1/threads') => jsonResponse(<Object>[]),
          ('POST', '/api/v1/drafts') => jsonResponse(draftJson('d1')),
          ('PATCH', '/api/v1/prefs') => jsonResponse({
            'revision': 2,
            'doc': doc,
          }),
          _ => jsonResponse({'error': 'not found'}, 404),
        };
      },
    );
    if (draft != null) {
      unawaited(
        openComposer(tester.element(find.byType(Scaffold).last), draft),
      );
      await settle(tester);
    }
  }

  TextField body(WidgetTester tester) =>
      tester.widget<TextField>(find.byKey(const Key('compose.body')));
  String text(WidgetTester tester) => body(tester).controller!.text;

  Future<void> from(WidgetTester tester, String email) async {
    await tester.tap(find.byKey(const Key('compose.from')));
    await settle(tester);
    await tester.tap(textContaining(email).last);
    await settle(tester);
  }

  testWidgets('new mail is signed; the other account signs its own', (
    tester,
  ) async {
    await pump(tester, const ComposeDraft());
    expect(text(tester), '\n\n-- \nLuca\nme@example.com\n');
    // Opened and nothing written: nothing to save.
    await tester.pump(const Duration(seconds: 3));
    expect(writes, isEmpty);

    // Tapping the empty space writes above the signature.
    await tester.tapAt(
      tester.getBottomLeft(find.byKey(const Key('compose.body'))) +
          const Offset(40, -30),
    );
    await settle(tester);
    expect(body(tester).controller!.selection.baseOffset, 0);

    body(tester).controller!.text = 'Hello${text(tester)}';
    await from(tester, 'two@example.com');
    expect(text(tester), 'Hello\n\n-- \nSecond\n');

    // Edited by hand: left alone from then on.
    body(tester).controller!.text = 'Hello\n\n-- \nSecond!\n';
    await from(tester, 'me@example.com');
    expect(text(tester), 'Hello\n\n-- \nSecond!\n');
    await tester.pump(const Duration(seconds: 3));
  });

  testWidgets('replies are signed above the quote', (tester) async {
    await pump(
      tester,
      const ComposeDraft(
        accountId: 'a2',
        body: quote,
        quoted: true,
        inReplyToMessage: 'm1',
        format: BodyFormat.markdown,
      ),
    );
    expect(text(tester), '\n\nSecond, short$quote');
    await from(tester, 'me@example.com');
    expect(text(tester), '\n\nLuca\nme@example.com$quote');
    await tester.pump(const Duration(seconds: 3));
  });

  testWidgets('another address signs its own, or nothing', (tester) async {
    accounts.first['aliases'] = ['shop@example.com', 'club@example.com'];
    addTearDown(() => accounts.first.remove('aliases'));
    await pump(tester, const ComposeDraft(), {
      '$accountId/shop@example.com': {'text': 'The shop'},
      '$accountId/club@example.com': {'text': ''},
    });
    await from(tester, 'shop@example.com');
    expect(text(tester), '\n\n-- \nThe shop\n');
    await from(tester, 'club@example.com');
    expect(text(tester), '');
    await tester.pump(const Duration(seconds: 3));
  });

  testWidgets('an address without one signs as the account', (tester) async {
    accounts.first['aliases'] = ['shop@example.com'];
    addTearDown(() => accounts.first.remove('aliases'));
    await pump(tester, const ComposeDraft());
    await from(tester, 'shop@example.com');
    expect(text(tester), '\n\n-- \nLuca\nshop@example.com\n');
  });

  testWidgets('settings: an address with one of its own', (tester) async {
    accounts.first['aliases'] = ['shop@example.com'];
    addTearDown(() => accounts.first.remove('aliases'));
    const key = '$accountId/shop@example.com';
    await pump(tester);
    Navigator.of(
      tester.element(find.byType(Scaffold).last),
    ).push(MaterialPageRoute<void>(builder: (_) => const SignaturesScreen()));
    await settle(tester);
    expect(find.text('Same as me@example.com'), findsOneWidget);
    await tester.tap(find.byKey(const Key('signature.$key')));
    await settle(tester);
    expect(find.byKey(const Key('signature.text')), findsNothing);
    await tester.tap(find.byKey(const Key('signature.likeMain')));
    await settle(tester);
    expect(find.text('Luca\nshop@example.com'), findsOneWidget);
    await tester.enterText(find.byKey(const Key('signature.text')), 'Shop');
    await tester.tap(find.byKey(const Key('signature.save')));
    await settle(tester);
    expect(jsonDecode(writes.last.body), {
      'signatures': {
        key: {'text': 'Shop', 'reply': null},
      },
    });
  });

  testWidgets('a reopened draft is not signed again', (tester) async {
    await pump(
      tester,
      ComposeDraft.fromDraft(Draft.fromJson(draftJson('d1', text: 'Hi'))),
    );
    expect(text(tester), 'Hi');
  });

  testWidgets('settings: write one, none for replies, for all accounts', (
    tester,
  ) async {
    await pump(tester);
    Navigator.of(
      tester.element(find.byType(Scaffold).last),
    ).push(MaterialPageRoute<void>(builder: (_) => const SignaturesScreen()));
    await settle(tester);
    expect(find.text('Luca · {email}'), findsOneWidget);
    await tester.tap(find.byKey(const Key('signature.a2')));
    await settle(tester);
    expect(find.byKey(const Key('signature.reply')), findsOneWidget);

    await tester.enterText(
      find.byKey(const Key('signature.text')),
      '{name}, Turin',
    );
    await settle(tester);
    expect(find.text('Work, Turin'), findsOneWidget);
    await tester.tap(find.byKey(const Key('signature.replies')));
    await settle(tester);
    await tester.tap(find.text('No signature').last);
    await settle(tester);
    await tester.tap(find.byKey(const Key('signature.everywhere')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('signature.save')));
    await settle(tester);
    expect(jsonDecode(writes.single.body), {
      'signatures': {
        for (final id in [accountId, 'a2'])
          id: {'text': '{name}, Turin', 'reply': ''},
      },
    });
  });
}
