import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/mail/thread_view.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late Set<String> inbox;
  late List<Map<String, dynamic>> actions;

  setUp(() {
    inbox = {'t0', 't1', 't2'};
    actions = [];
  });

  http.Response route(http.Request req) {
    final p = req.url.path;
    if (p.startsWith('/api/v1/threads/t') && !p.endsWith('/flags')) {
      final id = p.split('/').last;
      return jsonResponse([
        {
          'id': 'm-$id',
          'account_id': accountId,
          'thread_id': id,
          'subject': 'Subject $id',
          'from_addr': 'a@example.com',
          'is_seen': true,
        },
      ]);
    }
    switch (p) {
      case '/api/v1/setup':
        return jsonResponse({'needs_setup': false});
      case '/api/v1/auth/me':
        return jsonResponse(meJson());
      case '/api/v1/accounts':
        return jsonResponse([accountJson()]);
      case '/api/v1/mailboxes':
        return jsonResponse([]);
      case '/api/v1/threads':
        return jsonResponse([
          for (final id in ['t0', 't1', 't2'])
            if (inbox.contains(id)) threadJson(id, 'Subject $id'),
        ]);
      case '/api/v1/threads/actions':
        final body = jsonDecode(req.body) as Map<String, dynamic>;
        actions.add(body);
        inbox.removeAll((body['thread_ids'] as List).cast<String>());
        return jsonResponse({'changed': 1, 'skipped': []});
    }
    return jsonResponse({'error': 'not found'}, 404);
  }

  String? openThread(WidgetTester tester) {
    final f = find.byType(ThreadView);
    return f.evaluate().isEmpty ? null : tester.widget<ThreadView>(f).threadId;
  }

  Future<void> key(
    WidgetTester tester,
    LogicalKeyboardKey k, {
    String? char,
  }) async {
    await tester.sendKeyEvent(k, character: char);
    await settle(tester, 6);
  }

  testWidgets('j/k move, e archives and opens the next, Esc closes', (
    tester,
  ) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
    );
    expect(openThread(tester), isNull);
    await key(tester, LogicalKeyboardKey.keyJ, char: 'j');
    expect(openThread(tester), 't0');
    await key(tester, LogicalKeyboardKey.keyJ, char: 'j');
    expect(openThread(tester), 't1');
    await key(tester, LogicalKeyboardKey.keyK, char: 'k');
    expect(openThread(tester), 't0');

    await key(tester, LogicalKeyboardKey.keyE, char: 'e');
    expect(actions.single, {
      'thread_ids': ['t0'],
      'op': 'archive',
    });
    expect(openThread(tester), 't1');

    await key(tester, LogicalKeyboardKey.escape);
    expect(openThread(tester), isNull);
  });

  testWidgets('letters typed in the search bar are not shortcuts', (
    tester,
  ) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
    );
    await key(tester, LogicalKeyboardKey.slash, char: '/');
    await tester.enterText(find.byKey(const Key('search.bar')), 'je');
    await key(tester, LogicalKeyboardKey.keyJ, char: 'j');
    await key(tester, LogicalKeyboardKey.keyE, char: 'e');
    expect(openThread(tester), isNull);
    expect(actions, isEmpty);

    // Esc leaves the field; then ? opens the help.
    await key(tester, LogicalKeyboardKey.escape);
    await key(tester, LogicalKeyboardKey.slash, char: '?');
    expect(find.byType(AlertDialog), findsOneWidget);
  });
}
