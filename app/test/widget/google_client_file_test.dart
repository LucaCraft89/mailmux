import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/admin/google_client_file.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

Uint8List _json(Object o) => utf8.encode(jsonEncode(o));

void main() {
  test('only a web client is taken', () {
    String why(Uint8List b) {
      try {
        GoogleClientFile.parse(b);
      } on FormatException catch (e) {
        return e.message;
      }
      return '';
    }

    const c = {'client_id': 'id', 'client_secret': 's'};
    expect(why(_json({'web': c})), '');
    expect(why(_json({'installed': c})), 'not_web');
    expect(
      why(
        _json({
          'web': {'client_id': 'id'},
        }),
      ),
      'not_client',
    );
    expect(why(_json([1])), 'not_client');
    expect(why(Uint8List.fromList([0xff, 0xfe])), 'not_client');
  });

  testWidgets('the admin uploads the file of Google', (tester) async {
    const redirect = 'https://mail.example.com/api/v1/oauth/google/callback';
    final reqs = <http.Request>[];
    Object file = {'type': 'service_account'};
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      requests: reqs,
      overrides: [
        googleClientPickerProvider.overrideWithValue(() async => _json(file)),
      ],
      handler: (req) => switch (req.url.path) {
        '/api/v1/setup' => jsonResponse({'needs_setup': false}),
        '/api/v1/auth/me' => jsonResponse(meJson()),
        '/api/v1/accounts' || '/api/v1/threads' => jsonResponse([]),
        '/api/v1/admin/users' => jsonResponse([meJson()]),
        '/api/v1/admin/oauth/google' => jsonResponse({
          'configured': false,
          'client_id': '',
          'redirect_uri': redirect,
        }),
        _ => jsonResponse({'error': 'not found'}, 404),
      },
    );
    await tester.tap(find.text('Administration'));
    await settle(tester);
    await tester.tap(find.byKey(const Key('admin.tab.oauth')));
    await settle(tester);
    for (final id in ['google', 'microsoft', 'sso']) {
      expect(find.byKey(Key('admin.oauth.$id')), findsOneWidget);
    }
    await tester.tap(find.byKey(const Key('admin.oauth.google')));
    await settle(tester);

    Iterable<http.Request> saved() => reqs.where((r) => r.method == 'PUT');
    Future<void> upload() async {
      await tester.tap(find.byKey(const Key('admin.google.file')));
      await settle(tester);
    }

    await upload();
    expect(saved(), isEmpty);

    Map<String, Object> client(List<String> uris) => {
      'web': {
        'client_id': '1.apps.googleusercontent.com',
        'client_secret': 'shh',
        'redirect_uris': uris,
      },
    };
    final warning = find.byKey(const Key('admin.google.redirectMissing'));
    file = client(['https://other.example']);
    await upload();
    expect(jsonDecode(saved().single.body), {
      'client_id': '1.apps.googleusercontent.com',
      'client_secret': 'shh',
    });
    expect(warning, findsOneWidget);

    file = client([redirect]);
    await upload();
    expect(saved(), hasLength(2));
    expect(warning, findsNothing);
  });
}
