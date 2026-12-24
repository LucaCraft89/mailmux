import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<Map<String, dynamic>> drafts;
  late List<(String, String, Object?)> calls;
  late int sendStatus;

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

  testWidgets('ordinary drafts ask nothing', (tester) async {
    drafts.single.remove('asked_by');
    await open(tester);
    expect(banner, findsNothing);
  });
}
