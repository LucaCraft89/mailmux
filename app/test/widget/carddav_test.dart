import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/settings/contacts_screen.dart';
import 'package:mailmux/features/shell/home_shell.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  testWidgets('adds, signs in again, syncs and removes a CardDAV account', (
    tester,
  ) async {
    final sources = <Map<String, dynamic>>[];
    final writes = <http.Request>[];
    http.Response route(http.Request req) {
      final p = req.url.path;
      if (req.method != 'GET') writes.add(req);
      if (p == '/api/v1/carddav' && req.method == 'POST') {
        final b = jsonDecode(req.body) as Map<String, dynamic>;
        if (b['password'] != 'right') {
          return jsonResponse({'error': 'carddav_auth'}, 400);
        }
        sources
          ..clear()
          ..add({
            'id': 's1',
            'url': 'https://cloud.example.com/',
            'username': b['username'],
            'error': null,
            'synced_at': '2026-12-20T10:00:00Z',
            'contacts': 42,
          });
        return jsonResponse(sources.single);
      }
      if (p == '/api/v1/carddav/s1/sync') {
        sources.single['error'] = 'carddav_auth';
        return jsonResponse(sources.single);
      }
      if (p == '/api/v1/carddav/s1' && req.method == 'PATCH') {
        sources.single.addAll(jsonDecode(req.body) as Map<String, dynamic>);
        return jsonResponse(sources.single);
      }
      if (p == '/api/v1/carddav/s1' && req.method == 'DELETE') {
        sources.clear();
        return jsonResponse({'ok': true});
      }
      return switch (p) {
        '/api/v1/carddav' => jsonResponse(sources),
        '/api/v1/setup' => jsonResponse({'needs_setup': false}),
        '/api/v1/auth/me' => jsonResponse(meJson()),
        '/api/v1/accounts' => jsonResponse([accountJson()]),
        '/api/v1/mailboxes' => jsonResponse([]),
        '/api/v1/threads' => jsonResponse([]),
        '/api/v1/contacts/book' => jsonResponse([]),
        _ => jsonResponse({'error': 'not found'}, 404),
      };
    }

    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
    );
    Navigator.of(tester.element(find.byType(HomeShell)))
        .push(MaterialPageRoute<void>(builder: (_) => const ContactsScreen()));
    await settle(tester);
    await tester.tap(find.byKey(const Key('contacts.carddav')));
    await settle(tester);

    await tester.tap(find.byKey(const Key('carddav.add')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('dav.save')));
    await settle(tester);
    expect(writes, isEmpty);
    Future<void> type(String key, String v) =>
        tester.enterText(find.byKey(Key('dav.$key')), v);
    await type('url', 'cloud.example.com');
    await type('username', 'luca');
    await type('password', 'wrong');
    await tester.tap(find.byKey(const Key('dav.save')));
    await settle(tester);
    expect(textContaining('refused this user name or password'), findsWidgets);
    await type('password', 'right');
    await tester.tap(find.byKey(const Key('dav.save')));
    await settle(tester);
    expect(find.byType(AlertDialog), findsNothing);
    expect(textContaining('42 addresses'), findsWidgets);

    SwitchListTile write() => tester.widget<SwitchListTile>(
      find.byKey(const Key('carddav.write.s1')),
    );
    expect(write().value, isFalse);
    await tester.tap(find.byKey(const Key('carddav.write.s1')));
    await settle(tester);
    expect(write().value, isTrue);
    expect(writes.last.method, 'PATCH');

    await tester.tap(find.byKey(const Key('carddav.sync.s1')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('carddav.signin.s1')));
    await settle(tester);
    await type('password', 'right');
    await tester.tap(find.byKey(const Key('dav.save')));
    await settle(tester);
    expect(find.byKey(const Key('carddav.signin.s1')), findsNothing);
    expect(jsonDecode(writes.last.body)['url'], 'https://cloud.example.com/');

    await tester.tap(find.byKey(const Key('carddav.remove.s1')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('carddav.remove.confirm')));
    await settle(tester);
    expect(find.byKey(const Key('carddav.row.s1')), findsNothing);
  });
}
