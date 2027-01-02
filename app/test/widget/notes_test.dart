import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  String? note;
  var fail = false;
  final puts = <String>[];
  setUp(() {
    note = '';
    fail = false;
    puts.clear();
  });

  http.Response route(http.Request req) {
    final path = req.url.path.replaceFirst('/api/v1', '');
    if (req.method == 'PUT' && path == '/threads/t0/note') {
      if (fail) return jsonResponse({'error': 'nope'}, 500);
      note = (jsonDecode(req.body) as Map)['note'] as String;
      puts.add(note!);
      return jsonResponse({'note': note});
    }
    return switch (path) {
      '/setup' => jsonResponse({'needs_setup': false}),
      '/auth/me' => jsonResponse(meJson()),
      '/accounts' => jsonResponse([accountJson()]),
      '/mailboxes' => jsonResponse(<Object>[]),
      '/threads' => jsonResponse([
        {
          ...threadJson('t0', 'Invoice'),
          if (note != null && note!.isNotEmpty) 'note': note,
        },
      ]),
      '/threads/t0' => jsonResponse([
        {
          'id': 'm0',
          'account_id': accountId,
          'thread_id': 't0',
          'subject': 'Invoice',
          'from_addr': 'shop@x.example',
          'date': '2026-07-20T10:00:00Z',
          'is_seen': true,
          'thread_note': ?note,
        },
      ]),
      _ => jsonResponse({'error': 'not found'}, 404),
    };
  }

  Future<void> open(WidgetTester tester) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
    );
    await tester.tap(textContaining('Invoice').first);
    await settle(tester);
    await tester.tap(find.byKey(const Key('action.more')));
    await settle(tester);
  }

  testWidgets('a note is written, changed and taken away', (tester) async {
    await open(tester);
    await tester.tap(find.byKey(const Key('menu.note')));
    await settle(tester);
    expect(find.byKey(const Key('note.delete')), findsNothing);

    // What was written stays when the server refuses it.
    fail = true;
    await tester.enterText(find.byKey(const Key('note.text')), ' Call them ');
    await tester.tap(find.byKey(const Key('note.save')));
    await settle(tester);
    expect(find.byKey(const Key('note.error')), findsOneWidget);
    fail = false;
    await tester.tap(find.byKey(const Key('note.save')));
    await settle(tester);
    expect(puts, ['Call them']);
    expect(find.byKey(const Key('note.dialog')), findsNothing);
    expect(find.byKey(const Key('thread.note.t0')), findsOneWidget);

    await tester.tap(find.byKey(const Key('note.card')));
    await settle(tester);
    expect(
      tester
          .widget<TextField>(find.byKey(const Key('note.text')))
          .controller!
          .text,
      'Call them',
    );
    await tester.tap(find.byKey(const Key('note.delete')));
    await settle(tester);
    expect(puts.last, '');
    expect(find.byKey(const Key('note.card')), findsNothing);
    expect(find.byKey(const Key('thread.note.t0')), findsNothing);
  });

  testWidgets('servers without notes offer none', (tester) async {
    note = null;
    await open(tester);
    expect(find.byKey(const Key('menu.find')), findsOneWidget);
    expect(find.byKey(const Key('menu.note')), findsNothing);
  });
}
