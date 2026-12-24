import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  Map<String, dynamic> failed(String id, String error) => {
    'id': id,
    'account_id': accountId,
    'to': ['bob@example.org'],
    'subject': 'Subject $id',
    'send_at': '2026-12-01T08:00:00Z',
    'status': 'failed',
    'attempts': 0,
    'last_error': error,
  };

  testWidgets('a message that missed its time asks what to do', (tester) async {
    final requests = <http.Request>[];
    var outbox = [failed('q1', 'the server was not running when it was due')];
    await pumpApp(
      tester,
      requests: requests,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: (req) {
        if (req.url.path == '/api/v1/outbox/q1/send') {
          outbox = [];
          return jsonResponse({'ok': true});
        }
        return switch (req.url.path) {
          '/api/v1/setup' => jsonResponse({'needs_setup': false}),
          '/api/v1/auth/me' => jsonResponse(meJson()),
          '/api/v1/accounts' => jsonResponse([accountJson()]),
          '/api/v1/threads' || '/api/v1/mailboxes' => jsonResponse([]),
          '/api/v1/outbox' => jsonResponse(outbox),
          _ => jsonResponse({'error': 'not found'}, 404),
        };
      },
    );
    final banner = find.byKey(const Key('banner.unsent'));
    expect(banner, findsOneWidget);
    expect(textContaining('A message was not sent: Subject q1'), findsWidgets);
    await tester.tap(find.byKey(const Key('banner.unsent.open')));
    await settle(tester);
    expect(
      textContaining('Not sent: the server was off when it was due'),
      findsWidgets,
    );
    await tester.tap(find.byKey(const Key('outbox.q1.send')));
    await settle(tester);
    expect(find.byKey(const Key('outbox.empty')), findsOneWidget);
    await tester.pageBack();
    await settle(tester);
    expect(banner, findsNothing);
  });
}
