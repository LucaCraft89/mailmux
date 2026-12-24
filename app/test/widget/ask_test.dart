import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/ai/ask.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<Map<String, dynamic>> asked;
  late List<Object> events;

  Map<String, dynamic> source(int n) => {
    'n': n,
    'thread_id': 't$n',
    'subject': 'Subject $n',
    'from': 'From $n',
    'date': '2026-12-0${n}T10:00:00Z',
  };

  setUp(() {
    asked = [];
    events = [
      {
        'sources': [source(1), source(2), source(3)],
      },
      {
        'note': {'n': 2, 'text': 'It leaves at 9:40.'},
      },
      {'done': true},
    ];
  });

  http.Response route(http.Request req) {
    final p = req.url.path.replaceFirst('/api/v1', '');
    if (p == '/ai/ask') {
      asked.add(jsonDecode(req.body) as Map<String, dynamic>);
      return http.Response.bytes(
        utf8.encode(
          [for (final e in events) 'data: ${jsonEncode(e)}\n\n'].join(),
        ),
        200,
      );
    }
    return switch (p) {
      '/setup' => jsonResponse({'needs_setup': false}),
      '/auth/me' => jsonResponse(meJson()),
      '/accounts' => jsonResponse([accountJson()]),
      '/ai' => jsonResponse({'model': 'gemma', 'host': 'ollama', 'own': true}),
      '/ai/digest' => jsonResponse({'making': false, 'seen': true}),
      '/search' => jsonResponse({
        'threads': <Object>[],
        'highlight': <Object>[],
      }),
      '/prefs' => jsonResponse({'revision': 1, 'doc': <String, dynamic>{}}),
      _ => jsonResponse(<Object>[]),
    };
  }

  Future<void> start(WidgetTester tester, Size size) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
      size: size,
    );
    await settle(tester);
  }

  /// The end of a stream needs real time.
  Future<void> written(WidgetTester tester) async {
    await tester.runAsync(
      () => Future<void>.delayed(const Duration(milliseconds: 50)),
    );
    await settle(tester);
  }

  Finder answer(String s) =>
      find.byWidgetPredicate((w) => w is SelectableText && w.data == s);

  testWidgets('asks from a search and shows where the answer is from', (
    tester,
  ) async {
    await start(tester, const Size(400, 850));
    await tester.enterText(
      find.descendant(
        of: find.byKey(const Key('search.bar')),
        matching: find.byType(EditableText),
      ),
      'flight berlin',
    );
    await tester.testTextInput.receiveAction(TextInputAction.search);
    await settle(tester);
    await tester.tap(find.byKey(const Key('search.ask')));
    await settle(tester);
    await written(tester);
    expect(asked, [
      {'question': 'flight berlin', 'lang': 'en', 'host': 'ollama'},
    ]);
    expect(answer('It leaves at 9:40.'), findsOneWidget);
    Finder within(String key, String s) =>
        find.descendant(of: find.byKey(Key(key)), matching: find.text(s));
    expect(within('ask.note.2', 'Subject 2'), findsOneWidget);
    expect(
      find.descendant(
        of: find.byKey(const Key('ask.note.2')),
        matching: find.textContaining(RegExp('Dec 2|12/2/2026')),
      ),
      findsOneWidget,
    );
    expect(within('ask.others', 'Subject 1'), findsOneWidget);
    expect(within('ask.others', 'Subject 2'), findsNothing);
    await tester.tap(find.byKey(const Key('digest.source.t2')));
    await settle(tester);
    expect(find.byType(AskScreen), findsNothing);
  });

  testWidgets('says when nothing was found and warns of links', (tester) async {
    await start(tester, const Size(1400, 900));
    final entry = find.byKey(const Key('drawer.ask'));
    await tester.ensureVisible(entry);
    await settle(tester);
    await tester.tap(entry);
    await settle(tester);
    Future<void> ask() async {
      await tester.enterText(find.byKey(const Key('ask.question')), 'Why?');
      await settle(tester);
      await tester.tap(find.byKey(const Key('ask.go')));
      await settle(tester);
      await written(tester);
    }

    events = [
      {'sources': <Object>[]},
      {'done': true},
    ];
    await ask();
    expect(find.byKey(const Key('ask.nothing')), findsOneWidget);
    events = [
      {
        'sources': [source(1)],
      },
      {
        'note': {'n': 1, 'text': 'Pay at https://pay.example'},
      },
      {'done': true},
    ];
    await ask();
    expect(find.textContaining('Check who wrote it'), findsOneWidget);
    events = [
      {
        'sources': [source(1)],
      },
      {'done': true},
    ];
    await ask();
    expect(find.byKey(const Key('ask.unanswered')), findsOneWidget);
    events = [
      {'error': 'ai_slow'},
    ];
    await ask();
    expect(find.byKey(const Key('ai.error')), findsOneWidget);
  });
}
