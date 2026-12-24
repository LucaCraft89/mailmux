import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late Map<String, dynamic> signature;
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
        });
      case '/api/v1/messages/m0/signature/key':
        if (published && sameKey) signature = pgp('valid');
        return jsonResponse({'found': published, 'signature': signature});
      default:
        return jsonResponse({'error': 'not found'}, 404);
    }
  }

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
}
