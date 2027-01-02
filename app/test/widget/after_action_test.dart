import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/compose/compose_screen.dart';
import 'package:mailmux/features/mail/thread_view.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late Set<String> inbox;
  late List<Map<String, dynamic>> actions;
  late int sent;

  setUp(() {
    inbox = {'t0', 't1', 't2'};
    actions = [];
    sent = 0;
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
          'to_addrs': ['me@example.com'],
        },
      ]);
    }
    if (p.startsWith('/api/v1/messages/')) {
      return jsonResponse({'id': p.split('/').last, 'text': 'Hello'});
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
      case '/api/v1/send':
        sent++;
        return jsonResponse({
          'ok': true,
          'status': 'queued',
          'outbox_id': 'q1',
          'send_at': DateTime.now()
              .add(const Duration(seconds: 10))
              .toUtc()
              .toIso8601String(),
        });
      case '/api/v1/outbox/q1':
        return jsonResponse({
          'account_id': accountId,
          'to': ['a@example.com'],
          'subject': 'Re: Subject t1',
          'text': 'Hi',
        });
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

  Future<void> start(WidgetTester tester, {String? after, Size? size}) =>
      pumpApp(
        tester,
        stored: {
          'server_url': 'https://mail.example.com',
          'session_token': 't',
        },
        handler: route,
        size: size ?? const Size(1400, 900),
        initialPrefs: cachedPrefs({
          'reading': {'after': ?after},
        }),
      );

  Future<void> tap(WidgetTester tester, Finder f) async {
    await tester.tap(f.first);
    await settle(tester, 12);
  }

  const phone = Size(412, 915);

  for (final (after, size, want) in [
    (null, null, null),
    ('next', null, 't2'),
    ('previous', null, 't0'),
    (null, phone, null),
    ('next', phone, 't2'),
    ('previous', phone, 't0'),
  ]) {
    testWidgets('archiving opens $after (${size == null ? 'wide' : 'phone'})', (
      tester,
    ) async {
      await start(tester, after: after, size: size);
      await tap(tester, find.text('Subject t1'));
      expect(openThread(tester), 't1');
      await tap(tester, find.byKey(const Key('action.archive')));
      expect(actions.single['thread_ids'], ['t1']);
      expect(openThread(tester), want);
      if (want == null) return;
      // The last one: back to the list.
      await tap(tester, find.byKey(const Key('action.archive')));
      expect(actions.last['thread_ids'], [want]);
      expect(openThread(tester), isNull);
    });

    testWidgets(
      'send and archive, $after (${size == null ? 'wide' : 'phone'})',
      (tester) async {
        await start(tester, after: after, size: size);
        await tap(tester, find.text('Subject t1'));
        await tester.ensureVisible(find.byKey(const Key('reply.m-t1')));
        await tap(tester, find.byKey(const Key('reply.m-t1')));
        if (size != null) {
          await tap(tester, find.byKey(const Key('compose.more')));
        }
        await tap(tester, find.byKey(const Key('compose.sendArchive')));
        expect(sent, 1);
        expect(actions.single, {
          'thread_ids': ['t1'],
          'op': 'archive',
        });
        expect(find.byType(ComposeScreen), findsNothing);
        expect(openThread(tester), want);
        // Taking it back brings the conversation back as well.
        expect(textContaining('archived'), findsNothing);
        await tap(tester, find.byKey(const Key('sent.undo')));
        expect(find.byType(ComposeScreen), findsOneWidget);
        expect(actions.last, {
          'thread_ids': ['t1'],
          'op': 'inbox',
        });
        await tester.pump(const Duration(minutes: 5));
      },
    );
  }
}
