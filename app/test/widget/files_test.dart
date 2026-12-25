import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  // A picture of one pixel.
  final png = base64Decode(
    'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==',
  );
  Map<String, dynamic> file(
    int i, {
    String name = 'a.pdf',
    String kind = 'pdf',
  }) => {
    'message_id': 'm$i',
    'thread_id': 't$i',
    'account_id': 'a1',
    'subject': 'About $i',
    'from': 'Ann',
    'date': '2026-01-02T03:04:05.${100000 + i}Z',
    'n': 1,
    'part_index': 2,
    'filename': name,
    'content_type': 'application/octet-stream',
    'size': 2048,
    'kind': kind,
  };

  testWidgets('lists files, filters, searches and pages', (tester) async {
    final asked = <Map<String, String>>[];
    http.Response route(http.Request req) {
      final p = req.url.path;
      if (p == '/api/v1/files') {
        final q = req.url.queryParameters;
        asked.add(q);
        if (q['q'] == 'nothing') return jsonResponse([]);
        if (q['kind'] == 'image') {
          return jsonResponse([file(500, name: 'sea.jpg', kind: 'image')]);
        }
        if (q['before'] != null) return jsonResponse([file(60, name: 'z.zip')]);
        return jsonResponse([for (var i = 0; i < 60; i++) file(i)]);
      }
      if (p.endsWith('/thumbnail')) return http.Response.bytes(png, 200);
      return switch (p) {
        '/api/v1/setup' => jsonResponse({'needs_setup': false}),
        '/api/v1/auth/me' => jsonResponse(meJson()),
        '/api/v1/accounts' => jsonResponse([accountJson()]),
        '/api/v1/threads' || '/api/v1/mailboxes' => jsonResponse([]),
        _ => jsonResponse({'error': 'not found'}, 404),
      };
    }

    await pumpApp(
      tester,
      handler: route,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
    );
    await tester.tap(find.byKey(const Key('drawer.files')));
    await settle(tester);
    expect(find.text('a.pdf'), findsWidgets);
    expect(textContaining('Ann · About 0'), findsWidgets);
    expect(textContaining('2 KB'), findsWidgets);
    expect(asked, hasLength(1));

    await tester.drag(
      find.byKey(const Key('file.m0.1')),
      const Offset(0, -9000),
    );
    await settle(tester);
    expect(asked.last['before'], '2026-01-02T03:04:05.100059Z');
    expect(asked.last['before_id'], 'm59');
    expect(asked.last['before_n'], '1');
    await tester.drag(
      find.byType(CustomScrollView).last,
      const Offset(0, -900),
    );
    await settle(tester);
    expect(find.text('z.zip'), findsOneWidget);
    expect(asked, hasLength(2), reason: 'the last page was not full');

    await tester.tap(find.byKey(const Key('files.kind.image')));
    await settle(tester);
    expect(asked.last['kind'], 'image');
    expect(find.byType(SliverGrid), findsOneWidget);
    await tester.tap(find.byKey(const Key('file.m500.1')));
    await settle(tester);
    expect(find.byKey(const Key('attachment.viewer')), findsOneWidget);
    expect(find.text('sea.jpg'), findsOneWidget);
    await tester.sendKeyEvent(LogicalKeyboardKey.escape);
    await settle(tester);

    await tester.enterText(find.byKey(const Key('files.search')), 'nothing');
    await settle(tester);
    expect(asked.last, containsPair('q', 'nothing'));
    expect(find.text('No files here.'), findsOneWidget);
  });
}
