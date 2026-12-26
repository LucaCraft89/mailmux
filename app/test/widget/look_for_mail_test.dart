import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/mail/thread_list.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  const stored = {
    'server_url': 'https://mail.example.com',
    'session_token': 'tok',
  };

  Future<List<http.Request>> start(
    WidgetTester tester, {
    String? state,
    Size size = const Size(1400, 900),
  }) async {
    final reqs = <http.Request>[];
    var looked = false;
    await pumpApp(
      tester,
      stored: stored,
      size: size,
      requests: reqs,
      handler: (r) {
        switch (r.url.path) {
          case '/api/v1/setup':
            return jsonResponse({'needs_setup': false});
          case '/api/v1/auth/me':
            return jsonResponse(meJson());
          case '/api/v1/accounts':
            return jsonResponse([accountJson()]);
          case '/api/v1/sync' when state != null:
            looked = true;
            return jsonResponse({
              'accounts': [
                {'account_id': accountJson()['id'], 'state': state},
              ],
            });
          case '/api/v1/threads':
            return jsonResponse([
              if (looked) threadJson('new', 'Just arrived'),
              threadJson('t0', 'Was here'),
            ]);
        }
        return jsonResponse({'error': 'not found'}, 404);
      },
    );
    return reqs;
  }

  Iterable<http.Request> asked(List<http.Request> reqs) =>
      reqs.where((r) => r.url.path == '/api/v1/sync');

  testWidgets('pulling the list down asks the providers', (tester) async {
    final reqs = await start(tester, state: 'done', size: const Size(400, 800));
    expect(find.byKey(const Key('list.look')), findsNothing);
    await tester.fling(find.byType(ThreadList), const Offset(0, 400), 1000);
    await settle(tester, 40);
    expect(asked(reqs), hasLength(1));
    expect(jsonDecode(asked(reqs).single.body), {'accounts': null});
    expect(textContaining('Just arrived'), findsWidgets);
    // Nothing to say: it is there.
    expect(find.byKey(const Key('look.result')), findsNothing);
  });

  testWidgets('a button and a key do so on a computer', (tester) async {
    final reqs = await start(tester, state: 'done');
    await tester.tap(find.byKey(const Key('list.look')));
    await settle(tester);
    expect(asked(reqs), hasLength(1));
    await tester.sendKeyEvent(LogicalKeyboardKey.keyU, character: 'u');
    await settle(tester);
    expect(asked(reqs), hasLength(2));
  });

  for (final (state, says) in [
    ('importing', 'still being imported'),
    ('failed', 'did not answer properly'),
    ('needs_reauth', 'sign in again'),
    ('busy', 'still looking'),
  ]) {
    testWidgets('says why there is nothing new: $state', (tester) async {
      await start(tester, state: state);
      await tester.tap(find.byKey(const Key('list.look')));
      await settle(tester);
      expect(textContaining(says), findsWidgets);
      if (state == 'needs_reauth') {
        expect(find.text('Reconnect'), findsWidgets);
      }
      await tester.pump(const Duration(seconds: 20));
      await settle(tester);
    });
  }

  testWidgets('an older server only shows the list again', (tester) async {
    final reqs = await start(tester);
    final before = reqs.where((r) => r.url.path == '/api/v1/threads').length;
    await tester.tap(find.byKey(const Key('list.look')));
    await settle(tester);
    expect(
      reqs.where((r) => r.url.path == '/api/v1/threads').length,
      greaterThan(before),
    );
    expect(find.byKey(const Key('look.result')), findsNothing);
    expect(tester.takeException(), isNull);
  });
}
