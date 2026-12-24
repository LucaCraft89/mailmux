import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  final here = DateTime.now().timeZoneOffset.inMinutes;
  Future<List<Object?>> open(WidgetTester tester, Object? stored) async {
    Object? quiet = stored;
    final sent = <Object?>[];
    await pumpApp(
      tester,
      size: const Size(1400, 4000),
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: (http.Request req) {
        final path = req.url.path.replaceFirst('/api/v1', '');
        if (path == '/push/quiet') {
          if (req.method == 'PUT') sent.add(quiet = jsonDecode(req.body));
          return http.Response(jsonEncode(quiet), 200);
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
    return sent;
  }

  testWidgets('are set in the settings', (tester) async {
    final sent = await open(tester, null);
    await tester.tap(find.text('Settings'));
    await settle(tester);
    expect(find.byKey(const Key('quiet.starts')), findsNothing);
    await tester.tap(find.byKey(const Key('quiet.on')));
    await settle(tester);
    expect(sent.single, {
      'on': true,
      'starts': 22 * 60,
      'ends': 7 * 60,
      'weekends': false,
      'utc_offset': here,
    });
    expect(find.text('10:00 PM'), findsOneWidget);
    await tester.tap(find.byKey(const Key('quiet.weekends')));
    await settle(tester);
    expect((sent.last! as Map)['weekends'], true);
  });

  testWidgets('follow the clock of the device', (tester) async {
    final q = {'on': true, 'starts': 60, 'ends': 120, 'weekends': false};
    final sent = await open(tester, {...q, 'utc_offset': here + 60});
    expect(sent.single, {...q, 'utc_offset': here});
  });
}
