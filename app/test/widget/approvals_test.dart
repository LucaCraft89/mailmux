import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<Map<String, dynamic>> drafts;
  late List<(String, String, Object?)> calls;
  late int sendStatus;
  late List<Map<String, dynamic>> trash;
  late int left;

  setUp(() {
    drafts = [
      {
        'id': 'd1',
        'account_id': 'a1',
        'revision': 3,
        'to': ['Your bank <evil@x.example>'],
        'subject': 'Hello',
        'text': 'The whole text',
        'format': 'plain',
        'asked_by': 'Claude',
        'new_recipients': ['evil@x.example'],
      },
    ];
    calls = [];
    sendStatus = 200;
    trash = [];
    left = 0;
  });

  http.Response handler(http.Request r) {
    final path = r.url.path.replaceFirst('/api/v1', '');
    if (r.method != 'GET') {
      calls.add((
        r.method,
        path,
        r.body.isEmpty ? null : jsonDecode(r.body) as Object?,
      ));
    }
    switch (path) {
      case '/setup':
        return jsonResponse({'needs_setup': false});
      case '/auth/me':
        return jsonResponse(meJson());
      case '/accounts':
        return jsonResponse([accountJson()]);
      case '/drafts':
        return jsonResponse(drafts);
      case '/drafts/d1/send':
        if (sendStatus != 200) {
          return jsonResponse({'error': 'x'}, sendStatus);
        }
        drafts = [];
        return jsonResponse({'ok': true});
      case '/trash-requests':
        return jsonResponse(trash);
      case '/trash-requests/r1':
        if (trash.isEmpty) return jsonResponse({'error': 'x'}, 404);
        trash = [];
        return jsonResponse({'moved': 3, 'left': left});
      case '/drafts/d1':
        drafts = [];
        return jsonResponse({'ok': true});
      default:
        return jsonResponse(<Object>[]);
    }
  }

  Future<void> open(WidgetTester tester) => pumpApp(
    tester,
    handler: handler,
    stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
  );

  final banner = find.byKey(const Key('banner.approval'));
  final dialog = find.byKey(const Key('approval.dialog'));

  Future<void> review(WidgetTester tester) async {
    await tester.tap(find.byKey(const Key('banner.approval.review')));
    await settle(tester);
    expect(dialog, findsOneWidget);
  }

  Future<void> tap(WidgetTester tester, String key) async {
    await tester.tap(find.byKey(Key(key)));
    await settle(tester);
  }

  testWidgets('shows the whole message and sends what was shown', (
    tester,
  ) async {
    await open(tester);
    // The address, not the name the assistant gave it.
    expect(
      find.text('Claude asks to send a message to evil@x.example'),
      findsOneWidget,
    );
    await review(tester);
    expect(find.text('The whole text'), findsOneWidget);
    expect(find.byKey(const Key('approval.newRecipients')), findsOneWidget);
    expect(calls, isEmpty);
    await tap(tester, 'approval.send');
    final (method, path, body) = calls.single;
    expect((method, path), ('POST', '/drafts/d1/send'));
    expect((body! as Map)['revision'], 3);
    expect(dialog, findsNothing);
    expect(banner, findsNothing);
    await tester.pump(const Duration(seconds: 10));
  });

  testWidgets('a message changed meanwhile is not sent', (tester) async {
    sendStatus = 409;
    await open(tester);
    await review(tester);
    await tap(tester, 'approval.send');
    expect(find.textContaining('has been changed'), findsOneWidget);
    expect(dialog, findsNothing);
    await tester.pump(const Duration(seconds: 10));
  });

  testWidgets('later only hides the banner', (tester) async {
    await open(tester);
    await tap(tester, 'banner.approval.later');
    expect(banner, findsNothing);
    expect(calls, isEmpty);
  });

  testWidgets('discard deletes it', (tester) async {
    await open(tester);
    await review(tester);
    await tap(tester, 'approval.discard');
    expect(calls.single.$1, 'DELETE');
    expect(banner, findsNothing);
    await tester.pump(const Duration(seconds: 10));
  });

  Map<String, dynamic> request() => {
    'id': 'r1',
    'asked_by': 'Claude',
    'created_at': '2026-12-24T05:00:00Z',
    'messages': [
      for (final (i, thread) in ['t1', 't2', 't1'].indexed)
        {
          'id': 'm$i',
          'thread_id': thread,
          'subject': 'Subject $i',
          'from_addr': 'shop@x.example',
          'date': '2026-12-0${3 - i}T10:00:00Z',
        },
    ],
  };

  testWidgets('shows what would be deleted, by conversation', (tester) async {
    drafts = [];
    trash = [request()];
    await open(tester);
    expect(find.text('Claude asks to delete 2 conversations'), findsOneWidget);
    await tap(tester, 'banner.approval.review');
    expect(find.text('Subject 0'), findsOneWidget);
    expect(find.text('Subject 1'), findsOneWidget);
    expect(find.text('Subject 2'), findsNothing);
    expect(find.textContaining('shop@x.example (2)'), findsOneWidget);
    expect(calls, isEmpty);
    await tap(tester, 'trash.delete');
    expect(calls.single, ('POST', '/trash-requests/r1', null));
    expect(find.byKey(const Key('trash.dialog')), findsNothing);
    expect(find.text('Moved to Trash'), findsOneWidget);
    expect(banner, findsNothing);
    await tester.pump(const Duration(seconds: 10));
  });

  testWidgets('keeping it only ends the request', (tester) async {
    drafts = [];
    trash = [request()];
    await open(tester);
    await tap(tester, 'banner.approval.review');
    await tap(tester, 'trash.keep');
    expect(calls.single.$1, 'DELETE');
    expect(banner, findsNothing);
  });

  testWidgets('says what could not be deleted, and what was decided before', (
    tester,
  ) async {
    drafts = [];
    trash = [request()];
    left = 1;
    await open(tester);
    await tap(tester, 'banner.approval.review');
    await tap(tester, 'trash.delete');
    expect(find.textContaining('1 message could not be moved'), findsOneWidget);
    await tester.pump(const Duration(seconds: 10));
  });

  testWidgets('messages to send and delete are counted together', (
    tester,
  ) async {
    trash = [request()];
    await open(tester);
    expect(find.text('2 requests wait for your approval'), findsOneWidget);
    await tap(tester, 'banner.approval.later');
    expect(banner, findsNothing);
  });

  testWidgets('ordinary drafts ask nothing', (tester) async {
    drafts.single.remove('asked_by');
    await open(tester);
    expect(banner, findsNothing);
  });
}
