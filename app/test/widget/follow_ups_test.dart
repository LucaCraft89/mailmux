import 'dart:async';
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/compose/compose_draft.dart';
import 'package:mailmux/features/compose/compose_screen.dart';
import 'package:mailmux/features/mail/follow_ups.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<Map<String, dynamic>> stored;
  Map<String, dynamic>? sent;

  Map<String, dynamic> followUp(String id, {bool raised = true}) => {
    'id': id,
    'subject': 'Quote $id',
    'recipients': ['Rita'],
    'sent_at': '2026-12-20T09:00:00Z',
    'due': '2026-12-23T09:00:00Z',
    'raised': raised,
    'message_id': 'm$id',
    'thread_id': 't$id',
  };

  Future<void> open(WidgetTester tester, Widget page) async {
    sent = null;
    await pumpApp(
      tester,
      size: const Size(390, 1000),
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: (http.Request req) {
        final path = req.url.path;
        if (req.method == 'DELETE') {
          stored.removeWhere((f) => path.endsWith('/${f['id']}'));
          return jsonResponse({'ok': true});
        }
        if (path == '/api/v1/send') {
          sent = jsonDecode(req.body) as Map<String, dynamic>;
          return jsonResponse({'ok': true});
        }
        return switch (path) {
          '/api/v1/setup' => jsonResponse({'needs_setup': false}),
          '/api/v1/auth/me' => jsonResponse(meJson()),
          '/api/v1/accounts' => jsonResponse([accountJson()]),
          '/api/v1/mailboxes' => jsonResponse(<Object>[]),
          '/api/v1/threads' => jsonResponse(<Object>[]),
          '/api/v1/follow-ups' => jsonResponse(stored),
          _ => jsonResponse({'error': 'not found'}, 404),
        };
      },
    );
    unawaited(
      Navigator.of(tester.element(find.byType(Scaffold).first))
          .push(MaterialPageRoute<void>(builder: (_) => page)),
    );
    await settle(tester);
  }

  testWidgets('a reminder is asked for when writing', (tester) async {
    stored = [];
    await open(
      tester,
      const ComposeScreen(
        draft: ComposeDraft(
          accountId: accountId,
          to: ['a@y.example'],
          subject: 'Hi',
        ),
      ),
    );
    await tester.tap(find.byKey(const Key('compose.remind')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('compose.remind.3')));
    await settle(tester);
    expect(find.text('If no answer in 3 days'), findsOneWidget);
    await tester.tap(find.byKey(const Key('compose.send')));
    await settle(tester);
    expect(sent!['remind_days'], 3);
  });

  testWidgets('unanswered messages come up one by one', (tester) async {
    stored = [followUp('1'), followUp('2'), followUp('3', raised: false)];
    String? opened;
    await open(
      tester,
      Scaffold(body: FollowUpBanner(onOpen: (id, _) => opened = id)),
    );
    expect(find.textContaining('No answer to “Quote 1”'), findsWidgets);
    expect(find.textContaining('and 1 more'), findsWidgets);
    await tester.tap(find.byKey(const Key('banner.followUp.open')).last);
    expect(opened, 't1');
    await tester.tap(find.byKey(const Key('banner.followUp.done')).last);
    await settle(tester);
    expect(find.textContaining('No answer to “Quote 2”'), findsWidgets);
    expect(find.textContaining('more'), findsNothing);
    await tester.tap(find.byKey(const Key('banner.followUp.done')).last);
    await settle(tester);
    expect(find.byKey(const Key('banner.followUp')), findsNothing);
  });

  testWidgets('a reminder is called off', (tester) async {
    stored = [followUp('3', raised: false)];
    await open(tester, const Scaffold(body: FollowUpLine(messageId: 'm3')));
    expect(find.byKey(const Key('followUp.line')), findsOneWidget);
    await tester.tap(find.byKey(const Key('followUp.cancel')));
    await settle(tester);
    expect(find.byKey(const Key('followUp.line')), findsNothing);
    expect(stored, isEmpty);
  });
}
