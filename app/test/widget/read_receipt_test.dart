import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<http.Request> requests;
  late Map<String, dynamic> extra;
  Map<String, dynamic>? opens;
  Map<String, dynamic> me = {};

  setUp(() {
    opens = null;
    me = meJson();
  });

  Future<void> open(WidgetTester tester) async {
    requests = [];
    final row = {
      'id': 'm0',
      'account_id': accountId,
      'thread_id': 't0',
      'subject': 'Dinner',
      'from_addr': 'ann@example.org',
      'from_name': 'Ann',
      'to_addrs': ['me@example.com'],
      'is_seen': true,
      'mailboxes': ['inbox:INBOX'],
    };
    http.Response route(http.Request req) {
      if (req.url.path == '/api/v1/messages/m0/receipt') {
        extra = {};
        return jsonResponse({'ok': true});
      }
      if (req.url.path == '/api/v1/send') return jsonResponse({'ok': true});
      return switch (req.url.path) {
        '/api/v1/setup' => jsonResponse({'needs_setup': false}),
        '/api/v1/auth/me' => jsonResponse(me),
        '/api/v1/accounts' => jsonResponse([accountJson()]),
        '/api/v1/mailboxes' => jsonResponse([]),
        '/api/v1/threads' => jsonResponse([
          {
            ...threadJson('t0', 'Dinner'),
            if (extra.containsKey('opens')) ...{
              'opens': 'no',
              'to': ['Bob', 'carl@example.org'],
            },
          },
        ]),
        '/api/v1/threads/t0' => jsonResponse([row]),
        '/api/v1/messages/m0/opens' => http.Response(jsonEncode(opens), 200),
        '/api/v1/messages/m0' => jsonResponse({
          ...row,
          'text': 'At eight',
          'attachments': [],
          ...extra,
        }),
        _ => jsonResponse({'error': 'not found'}, 404),
      };
    }

    await tester.pumpWidget(const SizedBox());
    await pumpApp(
      tester,
      size: const Size(1400, 1400),
      handler: route,
      requests: requests,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
    );
  }

  Future<void> openMail(WidgetTester tester) async {
    await open(tester);
    await tester.tap(find.text('Dinner').first);
    await settle(tester);
  }

  Map<String, dynamic> answer() => jsonDecode(
    requests.singleWhere((r) => r.url.path.endsWith('/receipt')).body,
  ) as Map<String, dynamic>;

  testWidgets('Android prints a message, without what runs or loads', (
    tester,
  ) async {
    extra = {'html': '<p>At <b>eight</b></p>'};
    final calls = <MethodCall>[];
    var works = true;
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      const MethodChannel('mailmux/print'),
      (call) async {
        calls.add(call);
        return works;
      },
    );
    await openMail(tester);
    Future<void> print() async {
      await tester.tap(find.byKey(const Key('messageMore.m0')));
      await settle(tester);
      await tester.tap(find.byKey(const Key('print.m0')));
      await settle(tester);
    }

    await print();
    final sent = calls.single.arguments as Map;
    expect(sent['name'], 'Dinner');
    expect(sent['document'], contains('<p>At <b>eight</b></p>'));
    expect(sent['document'], contains("default-src 'none'"));
    expect(find.textContaining('went wrong'), findsNothing);
    works = false;
    await print();
    expect(find.textContaining('went wrong'), findsOneWidget);
    await tester.pump(const Duration(seconds: 10));
  });

  testWidgets('a mail that did not arrive, and sending it again', (
    tester,
  ) async {
    extra = {
      'bounce': {
        'message': 'm9',
        'recipients': [
          {
            'address': 'bo@y.example',
            'delayed': false,
            'reason': 'address',
            'detail': '550 5.1.1 No such user',
          },
          {'address': 'cy@y.example', 'delayed': true, 'reason': 'unreachable'},
        ],
      },
    };
    await openMail(tester);
    expect(find.text('Not delivered'), findsOneWidget);
    expect(find.textContaining('There is no such address'), findsOneWidget);
    expect(find.textContaining('still trying'), findsOneWidget);
    expect(find.textContaining('550'), findsNothing);
    await tester.tap(find.byKey(const Key('bounce.details')));
    await settle(tester);
    expect(find.textContaining('550 5.1.1'), findsOneWidget);
    await tester.tap(find.byKey(const Key('bounce.again')));
    await settle(tester);
    final asked = requests.singleWhere((r) => r.url.path.endsWith('/draft'));
    expect(asked.url.path, '/api/v1/messages/m9/draft');
    expect(jsonDecode(asked.body), {
      'again': true,
      'to': ['bo@y.example'],
    });

    // Only a delay, and the message is not here.
    extra = {
      'bounce': {
        'message': null,
        'recipients': [
          {'address': 'cy@y.example', 'delayed': true, 'reason': 'unreachable'},
        ],
      },
    };
    await openMail(tester);
    expect(find.textContaining('still trying'), findsOneWidget);
    expect(find.byKey(const Key('bounce.again')), findsNothing);
    await tester.pump(const Duration(seconds: 10));
  });

  testWidgets('a receipt goes out only when the user says so', (tester) async {
    extra = {'receipt_to': 'ann@example.org'};
    await openMail(tester);
    expect(textContaining('ann@example.org would like'), findsWidgets);
    expect(requests.where((r) => r.url.path.endsWith('/receipt')), isEmpty);
    await tester.tap(find.byKey(const Key('receipt.send.m0')));
    await settle(tester);
    expect(answer(), containsPair('send', true));
    expect(answer(), containsPair('subject', 'Read: Dinner'));
    expect(find.byKey(const Key('receipt.m0')), findsNothing);
    await tester.pump(const Duration(seconds: 10));
  });

  testWidgets('or never', (tester) async {
    extra = {'receipt_to': 'ann@example.org'};
    await openMail(tester);
    await tester.tap(find.byKey(const Key('receipt.no.m0')));
    await settle(tester);
    expect(answer(), containsPair('send', false));
    expect(find.byKey(const Key('receipt.m0')), findsNothing);
  });

  testWidgets('shows who read it', (tester) async {
    extra = {
      'read_by': [
        {'reader': 'bob@example.org', 'read_at': '2026-12-18T10:00:00Z'},
      ],
    };
    await openMail(tester);
    expect(textContaining('Read by bob@example.org'), findsWidgets);
    expect(find.byKey(const Key('receipt.m0')), findsNothing);
  });

  testWidgets('says whether it was opened, and hears of it', (tester) async {
    extra = {
      'opens': {'sent_at': '2026-12-18T09:00:00Z', 'opens': 0},
    };
    await openMail(tester);
    expect(textContaining('No sign yet'), findsWidgets);
    expect(find.byKey(const Key('thread.opens.t0')), findsOneWidget);
    expect(find.text('To: Bob, carl@example.org'), findsOneWidget);
    opens = {'opens': 0, 'auto_at': '2026-12-18T09:00:05Z', 'auto_by': 'apple'};
    await openMail(tester);
    expect(textContaining('automatically by Apple Mail'), findsWidgets);
    opens = {
      ...opens!,
      'opens': 2,
      'opened_at': '2026-12-18T10:00:00Z',
      'last_opened_at': '2026-12-18T12:00:00Z',
      'opened_by': 'gmail',
    };
    await openMail(tester);
    expect(textContaining('in Gmail\n2 times, last'), findsWidgets);
  });

  testWidgets('the composer puts a picture in, where the server can', (
    tester,
  ) async {
    extra = {};
    await open(tester);
    await tester.tap(find.text('Compose').first);
    await settle(tester);
    expect(find.byKey(const Key('compose.track')), findsNothing);
    me = {...meJson(), 'track_opens': true};
    await open(tester);
    await tester.tap(find.text('Compose').first);
    await settle(tester);
    await tester.tap(find.byKey(const Key('compose.track')));
    await settle(tester);
    expect(textContaining('hidden picture'), findsWidgets);
    await settle(tester, 100);
    expect(find.text('Shows when it is opened'), findsOneWidget);
    final saved = requests.lastWhere((r) => r.url.path.contains('/drafts'));
    expect(jsonDecode(saved.body), containsPair('track_opens', true));
    await tester.pump(const Duration(seconds: 10));
  });

  testWidgets('the composer asks for one', (tester) async {
    extra = {};
    await open(tester);
    await tester.tap(find.text('Compose').first);
    await settle(tester);
    await tester.tap(find.byKey(const Key('compose.receipt')));
    await settle(tester, 100);
    expect(find.text('Asks for a read receipt'), findsOneWidget);
    final saved = requests.lastWhere((r) => r.url.path.contains('/drafts'));
    expect(jsonDecode(saved.body), containsPair('ask_receipt', true));
  });
}
