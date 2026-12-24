import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/mail/senders.dart';
import 'package:mailmux/features/shell/home_shell.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<http.Request> writes;
  late List<Map<String, dynamic>> entries;
  late List<String> mailboxes;
  late bool filtered;

  setUp(() {
    writes = [];
    entries = [
      {
        'pattern': '@spam.example',
        'kind': 'block',
        'created_at': '2026-12-20T00:00:00Z',
      },
      {
        'pattern': 'friend@mail.example',
        'kind': 'allow',
        'created_at': '2026-12-20T00:00:00Z',
      },
    ];
    mailboxes = ['inbox:INBOX'];
    filtered = false;
  });

  http.Response route(http.Request req) {
    final p = req.url.path;
    if (req.method != 'GET') writes.add(req);
    if (p == '/api/v1/senders' && req.method == 'POST') {
      final b = jsonDecode(req.body) as Map<String, dynamic>;
      entries.add({...b, 'created_at': '2026-12-20T00:00:00Z'});
      return jsonResponse({'entry': b, 'moved': 3});
    }
    if (p.startsWith('/api/v1/contacts/') && req.method == 'PUT') {
      return jsonResponse({
        'email': Uri.decodeComponent(p.split('/').last),
        'name': (jsonDecode(req.body) as Map)['name'],
        'saved': true,
      });
    }
    if (p.startsWith('/api/v1/senders/') && req.method == 'DELETE') {
      final pat = Uri.decodeComponent(p.split('/').last);
      entries.removeWhere((e) => e['pattern'] == pat);
      return jsonResponse({'ok': true});
    }
    return switch (p) {
      '/api/v1/setup' => jsonResponse({'needs_setup': false}),
      '/api/v1/auth/me' => jsonResponse(meJson()),
      '/api/v1/accounts' => jsonResponse([accountJson()]),
      '/api/v1/mailboxes' => jsonResponse([]),
      '/api/v1/senders' => jsonResponse(entries),
      '/api/v1/threads' => jsonResponse([threadJson('t0', 'Deals')]),
      '/api/v1/threads/t0' => jsonResponse([
        {
          'id': 'm0',
          'account_id': accountId,
          'thread_id': 't0',
          'subject': 'Deals',
          'from_addr': 'Promo@News.Shop.example',
          'from_name': 'Shop',
          'to_addrs': ['me@example.com'],
          'is_seen': true,
          'mailboxes': mailboxes,
        },
      ]),
      '/api/v1/messages/m0' => jsonResponse({
        'id': 'm0',
        'account_id': accountId,
        'thread_id': 't0',
        'subject': 'Deals',
        'from_addr': 'Promo@News.Shop.example',
        'text': 'Buy now',
        'attachments': [],
        'spam_filtered': filtered,
      }),
      _ => jsonResponse({'error': 'not found'}, 404),
    };
  }

  Future<void> openThread(WidgetTester tester) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
      size: const Size(1400, 900),
    );
    await tester.tap(find.text('Deals').first);
    await settle(tester);
    await tester.tap(find.byKey(const Key('messageMore.m0')));
    await settle(tester);
  }

  testWidgets('block a whole domain from a message', (tester) async {
    await openThread(tester);
    expect(find.byKey(const Key('allowSender.m0')), findsNothing);
    await tester.tap(find.byKey(const Key('blockSender.m0')));
    await settle(tester);
    expect(find.text('Only promo@news.shop.example'), findsOneWidget);
    await tester.tap(find.byKey(const Key('block.domain')));
    await tester.tap(find.byKey(const Key('block.confirm')));
    await settle(tester);
    expect(jsonDecode(writes.single.body), {
      'pattern': '@news.shop.example',
      'kind': 'block',
    });
    expect(
      textContaining('Blocked @news.shop.example: 3 messages moved to Spam'),
      findsWidgets,
    );
  });

  testWidgets('adds the sender to contacts with their name', (tester) async {
    await openThread(tester);
    await tester.tap(find.byKey(const Key('addContact.m0')));
    await settle(tester);
    expect(find.text('Add contact'), findsWidgets);
    await tester.tap(find.byKey(const Key('contacts.save')));
    await settle(tester);
    expect(
      writes.single.url.path,
      '/api/v1/contacts/promo%40news.shop.example',
    );
    expect(jsonDecode(writes.single.body), {'name': 'Shop'});
  });

  testWidgets('in Spam the menu offers to always allow the sender', (
    tester,
  ) async {
    mailboxes = ['spam:Junk'];
    await openThread(tester);
    expect(find.byKey(const Key('blockSender.m0')), findsNothing);
    await tester.tap(find.byKey(const Key('allowSender.m0')));
    await settle(tester);
    expect(jsonDecode(writes.single.body), {
      'pattern': 'promo@news.shop.example',
      'kind': 'allow',
    });
  });

  testWidgets('what the filter moved says so and goes back in one tap', (
    tester,
  ) async {
    mailboxes = ['spam:Junk'];
    filtered = true;
    await openThread(tester);
    expect(find.text('Your spam filter moved this here'), findsOneWidget);
    await tester.tap(find.byKey(const Key('notSpam.m0')));
    await settle(tester);
    expect(jsonDecode(writes.single.body), {
      'thread_ids': ['t0'],
      'op': 'inbox',
    });
  });

  testWidgets('the settings screen lists, adds and removes senders', (
    tester,
  ) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
    );
    Navigator.of(tester.element(find.byType(HomeShell)))
        .push(MaterialPageRoute<void>(builder: (_) => const SendersScreen()));
    await settle(tester);
    expect(find.byKey(const Key('senders.row.@spam.example')), findsOneWidget);
    expect(find.text('Allowed'), findsOneWidget);

    await tester.tap(find.byKey(const Key('senders.remove.@spam.example')));
    await settle(tester);
    expect(writes.single.method, 'DELETE');
    expect(find.byKey(const Key('senders.row.@spam.example')), findsNothing);

    await tester.tap(find.byKey(const Key('senders.add')));
    await settle(tester);
    await tester.enterText(find.byKey(const Key('senders.pattern')), 'nope');
    await tester.tap(find.byKey(const Key('senders.save')));
    await settle(tester);
    expect(find.text('Enter an address or @domain'), findsOneWidget);
    await tester.enterText(
      find.byKey(const Key('senders.pattern')),
      '@Ads.Example',
    );
    await tester.tap(find.byKey(const Key('senders.save')));
    await settle(tester);
    expect(jsonDecode(writes.last.body), {
      'pattern': '@ads.example',
      'kind': 'block',
    });
    expect(find.byKey(const Key('senders.row.@ads.example')), findsOneWidget);
  });
}
