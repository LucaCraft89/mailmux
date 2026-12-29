import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/outside/outside_request.dart';
import 'package:mailmux/features/compose/compose_screen.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

class _Outside implements OutsideRequests {
  final waiting = <OutsideRequest>[];
  VoidCallback? changed;

  @override
  Future<OutsideRequest?> take() async =>
      waiting.isEmpty ? null : waiting.removeAt(0);

  @override
  void listen(VoidCallback? f) => changed = f;
}

void main() {
  test('reads mailto links', () {
    expect(OutsideRequest.parse('https://x.example'), isNull);
    final r = OutsideRequest.parse(
      'MAILTO:a+b@x.example,%22Lee%2C%20Kim%22%20%3Cc@x.example%3E'
      '?subject=Two%20words%0D%0ABcc:%20x&CC=d@x.example&bcc=e@x.example'
      '&to=f@x.example&body=1+1%0D%0A100%&attach=/etc/passwd#top',
    )!;
    expect(r.to, ['a+b@x.example', '"Lee, Kim" <c@x.example>', 'f@x.example']);
    expect(r.cc, ['d@x.example']);
    expect(r.bcc, ['e@x.example']);
    // One line: no header can be slipped in.
    expect(r.subject, 'Two words Bcc: x');
    // Broken escapes are kept as they are.
    expect(r.text, '1+1%0D%0A100%');
    expect(r.files, isEmpty);
    expect(OutsideRequest.parse('mailto:')!.to, isEmpty);
    expect(OutsideRequest.parse('mailto:?body=a%0D%0Ab')!.text, 'a\nb');
  });

  testWidgets('what other apps bring opens the composer', (tester) async {
    final outside = _Outside()
      ..waiting.add(
        OutsideRequest(
          to: const ['nia@friends.example'],
          subject: 'The view',
          text: 'Look <b>here</b>',
          files: [
            (
              name: '../ridge.jpg',
              type: 'image/jpeg',
              bytes: Uint8List.fromList([1, 2, 3]),
            ),
            (name: 'gone.pdf', type: 'application/pdf', bytes: null),
          ],
        ),
      );
    final requests = <http.Request>[];
    await pumpApp(
      tester,
      size: const Size(400, 800),
      stored: {
        'server_url': 'https://mail.example.com',
        'session_token': 'tok',
      },
      overrides: [outsideRequestsProvider.overrideWithValue(outside)],
      requests: requests,
      handler: (req) => switch (req.url.path) {
        '/api/v1/setup' => jsonResponse({'needs_setup': false}),
        '/api/v1/auth/me' => jsonResponse(meJson()),
        '/api/v1/accounts' => jsonResponse([accountJson()]),
        '/api/v1/uploads' => jsonResponse({
          'id': 'u1',
          'filename': 'ridge.jpg',
          'content_type': 'image/jpeg',
          'size': 3,
        }),
        _ => jsonResponse(<Object>[]),
      },
    );
    await settle(tester);
    final screen = tester.widget<ComposeScreen>(find.byType(ComposeScreen));
    expect(screen.draft.to, ['nia@friends.example']);
    expect(find.text('The view'), findsOneWidget);
    expect(find.textContaining('gone.pdf'), findsOneWidget);
    final up = requests.where((r) => r.url.path == '/api/v1/uploads');
    expect(up, hasLength(1));
    expect(up.single.url.queryParameters['filename'], '.._ridge.jpg');

    // Asked for while it is in front.
    outside.waiting.add(OutsideRequest.parse('mailto:lee@x.example')!);
    outside.changed!();
    await settle(tester);
    expect(
      tester.widget<ComposeScreen>(find.byType(ComposeScreen).last).draft.to,
      ['lee@x.example'],
    );
    await tester.pumpWidget(const SizedBox());
    await tester.pump(const Duration(minutes: 1));
  });
}
