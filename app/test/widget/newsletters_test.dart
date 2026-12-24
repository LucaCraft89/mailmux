import 'dart:async';
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/mail/newsletters.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  testWidgets('lists who writes and unsubscribes from one', (tester) async {
    final calls = <String>[];
    String? done;
    Map<String, Object?> sender(
      String address,
      List<String> uris, {
      bool oneClick = false,
      String? at,
    }) => {
      'account_id': accountId,
      'address': address,
      'name': address.split('@').first,
      'messages': 12,
      'read': 0,
      'last_date': '2026-12-24T10:00:00Z',
      'message_id': 'm-${address.split('@').first}',
      'list_unsubscribe': {'uris': uris, 'one_click': oneClick},
      'unsubscribed_at': at,
      'accepted': at != null,
    };
    await pumpApp(
      tester,
      size: const Size(390, 844),
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: (http.Request req) {
        final path = req.url.path.replaceFirst('/api/v1', '');
        if (path.endsWith('/unsubscribe') || path.endsWith('/started')) {
          calls.add('$path ${req.body}');
          if (path.endsWith('/unsubscribe')) done = '2026-12-24T12:00:00Z';
          return jsonResponse({'ok': true});
        }
        return switch (path) {
          '/setup' => jsonResponse({'needs_setup': false}),
          '/auth/me' => jsonResponse(meJson()),
          '/accounts' => jsonResponse([accountJson()]),
          '/mailboxes' || '/threads' => jsonResponse(<Object>[]),
          '/newsletters' => jsonResponse({
            'days': 90,
            'newsletters': [
              sender(
                'shop@x.example',
                ['https://x.example/u'],
                oneClick: true,
                at: done,
              ),
              sender('old@y.example', [
                'mailto:out@y.example',
              ], at: '2026-11-01T10:00:00Z'),
              sender('list@z.example', ['mailto:out@z.example']),
            ],
          }),
          _ => jsonResponse({'error': 'not found'}, 404),
        };
      },
    );
    unawaited(
      Navigator.of(tester.element(find.byType(Scaffold).first)).push(
        MaterialPageRoute<void>(builder: (_) => const NewslettersScreen()),
      ),
    );
    await settle(tester);
    expect(find.text('12 messages, none read'), findsNWidgets(3));
    // Asked weeks ago, wrote yesterday.
    expect(textContaining('Unsubscribed on Nov 1, 2026'), findsWidgets);
    expect(textContaining('Still writing'), findsWidgets);
    expect(
      find.byKey(const Key('newsletter.unsubscribe.old@y.example')),
      findsNothing,
    );

    await tester.tap(
      find.byKey(const Key('newsletter.unsubscribe.shop@x.example')),
    );
    await settle(tester);
    await tester.tap(find.byKey(const Key('unsubscribe.confirm')));
    await settle(tester);
    expect(calls.single, startsWith('/messages/m-shop/unsubscribe'));
    expect(textContaining('Unsubscribed on Dec 24, 2026'), findsWidgets);
    await settle(tester, 200);

    await tester.tap(
      find.byKey(const Key('newsletter.unsubscribe.list@z.example')),
    );
    await settle(tester);
    await tester.tap(find.byKey(const Key('unsubscribe.confirm')));
    await settle(tester);
    expect(calls.last, startsWith('/newsletters/started'));
    expect(jsonDecode(calls.last.split(' ').last), {
      'account_id': accountId,
      'address': 'list@z.example',
    });
    expect(textContaining('out@z.example'), findsWidgets);
  });
}
