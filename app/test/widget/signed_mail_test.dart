import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/l10n/l10n.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  test('encrypted mail has a name in lists', () {
    final l = lookupAppLocalizations(const Locale('en'));
    expect(l.subjectOf('...', ''), 'Encrypted message');
    expect(l.subjectOf('...', 'see below'), '...');
    expect(l.subjectOf(' ', ''), '(no subject)');
  });

  Map<String, dynamic>? signature;
  Map<String, dynamic>? encryption;
  var keys = <Map<String, dynamic>>[];
  Map<String, dynamic>? sent;
  String? enclosed;
  var theirs = false;
  setUp(() {
    encryption = null;
    keys = [];
    sent = null;
    enclosed = null;
    theirs = false;
  });
  var published = true;
  var sameKey = true;

  Map<String, dynamic> pgp(String status) => {
    'kind': 'openpgp',
    'status': status,
    'addresses': status == 'no_key' ? <String>[] : ['anna@example.com'],
    'key': '0123456789ABCDEF',
    'key_source': status == 'no_key' ? null : 'domain',
    'signed_at': '2026-12-24T10:00:00Z',
  };

  http.Response route(http.Request req) {
    const row = {
      'id': 'm0',
      'account_id': accountId,
      'thread_id': 't0',
      'subject': 'Bonifico',
      'from_addr': 'anna@example.com',
      'from_name': 'Anna',
      'to_addrs': ['me@example.com'],
      'is_seen': true,
      'mailboxes': ['INBOX'],
    };
    switch (req.url.path) {
      case '/api/v1/setup':
        return jsonResponse({'needs_setup': false});
      case '/api/v1/auth/me':
        return jsonResponse(meJson());
      case '/api/v1/accounts':
        return jsonResponse([accountJson()]);
      case '/api/v1/mailboxes':
        return jsonResponse([]);
      case '/api/v1/threads':
        return jsonResponse([threadJson('t0', 'Bonifico')]);
      case '/api/v1/threads/t0':
        return jsonResponse([row]);
      case '/api/v1/messages/m0':
        return jsonResponse({
          ...row,
          'text': 'Ciao',
          'attachments': [],
          'signature': signature,
          'encryption': ?encryption,
        });
      case '/api/v1/messages/m0/signature/key':
        final accepted = req.url.queryParameters['accept'];
        if (published && sameKey || accepted != null && accepted == enclosed) {
          signature = pgp('valid');
        }
        return jsonResponse({
          'found': published,
          'enclosed': accepted == null ? enclosed : null,
          'signature': signature,
        });
      case '/api/v1/keys/people':
        if (req.method == 'PUT') theirs = true;
        return jsonResponse({
          'missing': theirs ? <String>[] : ['anna@example.com'],
        });
      case '/api/v1/send' || '/api/v1/drafts/d1/send':
        sent ??= jsonDecode(req.body) as Map<String, dynamic>;
        return jsonResponse({'ok': true});
      case '/api/v1/keys':
        if (req.method == 'GET') return jsonResponse(keys);
        final body = jsonDecode(req.body) as Map<String, dynamic>;
        if (body['passphrase'] != 'right') {
          return jsonResponse({'error': 'key_passphrase'}, 400);
        }
        keys = [
          {
            'fingerprint': 'ABCD1234',
            'addresses': ['me@example.com'],
            'public_key': 'PUBLIC',
          },
        ];
        encryption = {'status': 'opened', 'subject': 'The real subject'};
        signature = null;
        return jsonResponse(keys.single);
      default:
        return jsonResponse({'error': 'not found'}, 404);
    }
  }

  List<String> texts(WidgetTester tester) => [
    for (final e in tester.widgetList<EditableText>(find.byType(EditableText)))
      e.controller.text,
  ];

  Future<void> open(WidgetTester tester) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
      size: const Size(1400, 900),
    );
    await tester.tap(find.text('Bonifico').first);
    await settle(tester);
  }

  testWidgets('who signed, with the certificate a tap away', (tester) async {
    signature = {
      'kind': 'smime',
      'status': 'valid',
      'addresses': ['anna@example.com'],
      'name': 'Anna Rossi',
      'issuer': 'Actalis',
      'signed_at': '2026-12-24T10:00:00Z',
    };
    await open(tester);
    await tester.tap(find.text('Signed by anna@example.com'));
    await settle(tester);
    expect(find.byKey(const Key('signature.sheet')), findsOneWidget);
    expect(find.text('Actalis'), findsOneWidget);
    expect(find.textContaining('not the subject'), findsOneWidget);
    expect(find.byKey(const Key('signature.sheet.find')), findsNothing);
  });

  testWidgets('the sender\'s key is looked up when asked', (tester) async {
    signature = pgp('no_key');
    published = false;
    await open(tester);
    expect(find.text('Signed, key not known'), findsOneWidget);
    await tester.tap(find.byKey(const Key('signature.find.m0')));
    await settle(tester);
    expect(find.text('No key is published for anna@example.com'), findsWidgets);
    published = true;
    sameKey = false;
    await tester.tap(find.byKey(const Key('signature.find.m0')));
    await settle(tester);
    expect(find.textContaining('not the one that signed'), findsWidgets);
    sameKey = true;
    await tester.tap(find.byKey(const Key('signature.find.m0')));
    await settle(tester);
    expect(find.text('Signed by anna@example.com'), findsOneWidget);
    expect(find.byKey(const Key('signature.find.m0')), findsNothing);
  });

  testWidgets('a changed message says so', (tester) async {
    signature = pgp('changed');
    await open(tester);
    expect(
      find.text('The signature does not match this message'),
      findsOneWidget,
    );
  });

  testWidgets('an encrypted message says why it is empty', (tester) async {
    signature = {'kind': 'smime', 'status': 'encrypted', 'addresses': []};
    await open(tester);
    expect(find.text('This message is encrypted'), findsOneWidget);
  });

  testWidgets('a key opens an encrypted message', (tester) async {
    signature = {'kind': 'openpgp', 'status': 'encrypted', 'addresses': []};
    encryption = {'status': 'no_key'};
    await open(tester);
    expect(find.textContaining('does not have'), findsOneWidget);
    await tester.tap(find.byKey(const Key('encryption.key.m0')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('pgp.import')));
    await settle(tester);
    await tester.enterText(find.byKey(const Key('pgp.key')), 'KEY');
    await tester.enterText(find.byKey(const Key('pgp.passphrase')), 'wrong');
    await settle(tester);
    await tester.tap(find.byKey(const Key('pgp.ok')));
    await settle(tester);
    expect(find.textContaining('not the passphrase'), findsOneWidget);
    await tester.enterText(find.byKey(const Key('pgp.passphrase')), 'right');
    await tester.tap(find.byKey(const Key('pgp.ok')));
    await settle(tester);
    expect(find.byKey(const Key('pgp.ABCD1234')), findsOneWidget);
    await tester.pageBack();
    await settle(tester);
    expect(find.byKey(const Key('encryption.opened')), findsOneWidget);
    expect(find.text('The real subject'), findsOneWidget);
    expect(find.text('This message is encrypted'), findsNothing);

    // The answer is encrypted as well, so it has the text and the subject.
    await tester.ensureVisible(find.text('Reply').last);
    await tester.tap(find.text('Reply').last);
    await settle(tester);
    expect(texts(tester).where((t) => t.contains('> Ciao')), isNotEmpty);
    expect(texts(tester), contains('Re: The real subject'));
    await tester.pump(const Duration(milliseconds: 500));
    await settle(tester);
    expect(find.textContaining('No OpenPGP key is known'), findsOneWidget);
    await tester.tap(find.byKey(const Key('compose.send')));
    await settle(tester);
    expect(find.textContaining('No OpenPGP key is known'), findsNWidgets(2));
    expect(sent, isNull);

    await tester.tap(find.byKey(const Key('compose.key.anna@example.com')));
    await settle(tester);
    await tester.enterText(find.byKey(const Key('pgp.key')), 'THEIRS');
    await settle(tester);
    await tester.tap(find.byKey(const Key('pgp.ok')));
    await settle(tester);
    await tester.pump(const Duration(milliseconds: 500));
    await settle(tester);
    expect(find.textContaining('Only the recipients'), findsOneWidget);
    await tester.tap(find.byKey(const Key('compose.send')));
    await settle(tester);
    expect(sent?['encrypt'], true);
    expect(sent?['subject'], 'Re: The real subject');
    await tester.pump(const Duration(seconds: 30));
  });

  testWidgets('without encryption the secret stays out', (tester) async {
    encryption = {'status': 'opened', 'subject': 'The real subject'};
    signature = null;
    await open(tester);
    await tester.ensureVisible(find.text('Reply').last);
    await tester.tap(find.text('Reply').last);
    await settle(tester);
    await tester.pump(const Duration(milliseconds: 500));
    await settle(tester);
    await tester.tap(find.byKey(const Key('compose.encrypt.off')));
    await settle(tester);
    expect(texts(tester).where((t) => t.contains('> Ciao')), isEmpty);
    expect(texts(tester), contains('Re: Bonifico'));
    expect(find.byKey(const Key('compose.encrypted')), findsNothing);
    await tester.pump(const Duration(seconds: 6));
  });

  testWidgets('a key that came with the message is asked about', (
    tester,
  ) async {
    signature = pgp('no_key');
    published = false;
    enclosed = 'FFFF0000';
    await open(tester);
    await tester.tap(find.byKey(const Key('signature.find.m0')));
    await settle(tester);
    expect(find.text('FFFF 0000'), findsOneWidget);
    await tester.tap(find.byKey(const Key('signature.accept')));
    await settle(tester);
    expect(find.text('Signed by anna@example.com'), findsOneWidget);
  });

  testWidgets('a damaged one stays closed', (tester) async {
    signature = {'kind': 'openpgp', 'status': 'encrypted', 'addresses': []};
    encryption = {'status': 'damaged'};
    await open(tester);
    expect(find.textContaining('changed or cut off'), findsOneWidget);
    expect(find.byKey(const Key('encryption.key.m0')), findsNothing);
  });
}
