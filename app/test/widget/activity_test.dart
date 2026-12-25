import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/settings/activity_screen.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  testWidgets('signs out the other devices', (tester) async {
    var devices = 9;
    await pumpApp(
      tester,
      size: const Size(1400, 4000),
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: (http.Request req) {
        final path = req.url.path.replaceFirst('/api/v1', '');
        if (path == '/auth/sessions') {
          if (req.method == 'DELETE') {
            devices = 1;
            return jsonResponse({'revoked': 8});
          }
          return jsonResponse([
            for (var i = devices - 1; i >= 0; i--)
              {
                'id': '$i',
                'device_name': 'Device $i',
                'created_at': '2026-12-24T10:00:00Z',
                'last_seen': '2026-12-24T10:00:00Z',
                'current': i == 0,
              },
          ]);
        }
        return switch (path) {
          '/setup' => jsonResponse({'needs_setup': false}),
          '/auth/me' => jsonResponse(meJson()),
          '/accounts' => jsonResponse([accountJson()]),
          '/mailboxes' || '/threads' => jsonResponse(<Object>[]),
          _ => jsonResponse({'error': 'not found'}, 404),
        };
      },
    );
    await tester.tap(find.text('Settings'));
    await settle(tester);
    expect(find.textContaining('Device '), findsNWidgets(4));
    expect(find.text('Device 0'), findsOneWidget);
    await tester.tap(find.text('Show 5 more'));
    await settle(tester);
    expect(find.textContaining('Device '), findsNWidgets(9));
    await tester.tap(find.byKey(const Key('sessions.revokeOthers')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('sessions.revokeOthers.confirm')));
    await settle(tester);
    expect(find.textContaining('Device '), findsOneWidget);
    expect(find.byKey(const Key('sessions.revokeOthers')), findsNothing);
  });

  testWidgets('shows who signed in, a page at a time', (tester) async {
    final asked = <String>[];
    Map<String, Object?> entry(
      int id,
      String action, {
      Object detail = const <String, Object>{},
      String? ip,
      String? agent,
    }) => {
      'id': id,
      'at': '2026-12-24T10:00:00Z',
      'action': action,
      'agent': agent,
      'account': null,
      'detail': detail,
      'ip': ip,
    };
    await pumpApp(
      tester,
      size: const Size(390, 844),
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: (http.Request req) {
        final path = req.url.path.replaceFirst('/api/v1', '');
        if (path == '/activity') {
          final q = req.url.queryParameters;
          asked.add('${q['kind']} ${q['before']}');
          return jsonResponse([
            if (q['kind'] == 'assistants')
              entry(9, 'mcp.search_mail', agent: 'Claude')
            else if (q['before'] == null) ...[
              entry(
                99,
                'login.success',
                detail: {'device': 'Firefox'},
                ip: '192.0.2.1',
              ),
              for (var i = 98; i > 49; i--)
                entry(i, 'login.failed', ip: '198.51.100.7'),
            ] else
              entry(3, 'sso.configured'),
          ]);
        }
        return switch (path) {
          '/setup' => jsonResponse({'needs_setup': false}),
          '/auth/me' => jsonResponse(meJson()),
          '/accounts' => jsonResponse([accountJson()]),
          '/mailboxes' || '/threads' => jsonResponse(<Object>[]),
          _ => jsonResponse({'error': 'not found'}, 404),
        };
      },
    );
    Navigator.of(tester.element(find.byType(Scaffold).first))
        .push(MaterialPageRoute<void>(builder: (_) => const ActivityScreen()));
    await settle(tester);
    expect(find.text('Signed in: Firefox'), findsOneWidget);
    expect(textContaining('from 192.0.2.1'), findsWidgets);
    expect(find.text('Failed sign-in: wrong password'), findsOneWidget);
    expect(textContaining('49 times'), findsWidgets);

    await tester.tap(find.byKey(const Key('activity.more')));
    await settle(tester);
    expect(find.text('sso configured'), findsOneWidget);
    expect(find.byKey(const Key('activity.more')), findsNothing);

    await tester.tap(find.text('Assistants'));
    await settle(tester);
    expect(find.text('Claude: search mail'), findsOneWidget);
    expect(find.text('Signed in: Firefox'), findsNothing);
    expect(asked, ['security null', 'security 50', 'assistants null']);
  });
}
