import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/prefs/ui_prefs.dart';
import 'package:mailmux/features/ai/ai.dart';
import 'package:mailmux/features/compose/outgoing.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

String written(List<String> parts, {String? end = '{"done":true}'}) => [
  ': sign of life\n\n',
  for (final p in parts) 'data: ${jsonEncode({'text': p})}\n\n',
  if (end != null) 'data: $end\n\n',
].join();

void main() {
  final loggedIn = {
    'server_url': 'https://mail.example.com',
    'session_token': 'tok',
  };
  late List<(String, Map<String, dynamic>)> asked;
  late String answer;
  late bool own;
  late Map<String, dynamic> prefs;

  setUp(() {
    asked = [];
    answer = written(['First part, ', 'è così.']);
    own = true;
    prefs = {};
  });

  http.Response route(http.Request req) {
    final p = req.url.path;
    if (p == '/api/v1/prefs') {
      if (req.method == 'PATCH') {
        prefs =
            mergePatch(prefs, jsonDecode(req.body))! as Map<String, dynamic>;
      }
      return jsonResponse({'revision': 1, 'doc': prefs});
    }
    if (p == '/api/v1/ai') {
      return jsonResponse({
        'model': 'gemma',
        'host': own ? 'ollama' : 'api.example.com',
        'own': own,
      });
    }
    if (p.startsWith('/api/v1/ai/')) {
      asked.add((
        p.substring(11),
        jsonDecode(req.body) as Map<String, dynamic>,
      ));
      return http.Response.bytes(utf8.encode(answer), 200);
    }
    if (p.startsWith('/api/v1/threads/') && p.endsWith('/flags')) {
      return jsonResponse({'ok': true});
    }
    return switch (p) {
      '/api/v1/setup' => jsonResponse({'needs_setup': false}),
      '/api/v1/auth/me' => jsonResponse(meJson()),
      '/api/v1/accounts' => jsonResponse([accountJson()]),
      '/api/v1/mailboxes' => jsonResponse([]),
      '/api/v1/threads' => jsonResponse([threadJson('t0', 'Subject t0')]),
      '/api/v1/threads/t0' => jsonResponse([
        {
          'id': 'm0',
          'account_id': accountId,
          'thread_id': 't0',
          'subject': 'Subject t0',
          'from_addr': 'alice@example.com',
          'from_name': 'Alice',
          'to_addrs': ['me@example.com'],
          'is_seen': true,
          'mailboxes': ['INBOX'],
        },
      ]),
      '/api/v1/messages/m0' => jsonResponse({
        'id': 'm0',
        'account_id': accountId,
        'thread_id': 't0',
        'subject': 'Subject t0',
        'from_addr': 'alice@example.com',
        'text': 'Original words',
        'attachments': [],
      }),
      _ => jsonResponse({'error': 'not found'}, 404),
    };
  }

  Future<void> open(
    WidgetTester tester,
    Map<String, dynamic> doc, {
    Size size = const Size(1400, 900),
  }) async {
    prefs = doc;
    await pumpApp(
      tester,
      stored: loggedIn,
      handler: route,
      size: size,
      initialPrefs: cachedPrefs(doc),
    );
    await tester.tap(find.text('Subject t0').first);
    await settle(tester);
  }

  Finder shownText(String s) =>
      find.byWidgetPredicate((w) => w is SelectableText && w.data == s);

  /// The end of a stream arrives outside the test's own clock.
  Future<void> answered(WidgetTester tester) async {
    await tester.runAsync(() async {
      for (var i = 0; i < 10; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 5));
        await tester.pump();
      }
    });
    await settle(tester);
  }

  final summarise = find.byKey(const Key('ai.summarise'));

  testWidgets('a summary is written when asked for, and kept', (tester) async {
    await open(tester, {});
    expect(asked, isEmpty);
    await tester.tap(summarise);
    await answered(tester);
    expect(asked.single.$1, 'summary');
    expect(asked.single.$2, {'thread_id': 't0', 'lang': 'en'});
    expect(shownText('First part, è così.'), findsOneWidget);
    expect(find.textContaining('on your own server'), findsOneWidget);
    // Closed and opened again: no second request.
    await tester.tap(find.byKey(const Key('thread.close')));
    await settle(tester);
    await tester.tap(find.text('Subject t0').first);
    await settle(tester);
    expect(shownText('First part, è così.'), findsOneWidget);
    expect(asked, hasLength(1));
  });

  testWidgets('half an answer does not pass for a whole one', (tester) async {
    for (final (end, says) in [
      (null, 'broke off'),
      ('{"error":"ai_busy"}', 'busy'),
    ]) {
      answer = written(['Half'], end: end);
      await open(tester, {});
      await tester.tap(summarise);
      await answered(tester);
      expect(
        tester.widget<Text>(find.byKey(const Key('ai.error'))).data,
        contains(says),
      );
      await tester.pumpWidget(const SizedBox());
    }
  });

  testWidgets('a company gets mail only after the user agreed', (tester) async {
    own = false;
    await open(tester, {});
    await tester.tap(summarise);
    await settle(tester);
    expect(find.text('Send mail to api.example.com?'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await settle(tester);
    expect(asked, isEmpty);
    await tester.tap(summarise);
    await settle(tester);
    await tester.tap(find.byKey(const Key('ai.agree')));
    await answered(tester);
    expect(asked, hasLength(1));
    expect(prefs['ai'], {'agreed': 'api.example.com'});
  });

  testWidgets('hidden by the user', (tester) async {
    await open(tester, {
      'ai': {'hidden': true},
    });
    expect(summarise, findsNothing);
  });

  for (final size in const [Size(1400, 900), Size(390, 844)]) {
    testWidgets('a drafted answer lands above the quote (${size.width})', (
      tester,
    ) async {
      await open(tester, {}, size: size);
      await tester.tap(find.byKey(const Key('reply.m0')));
      await settle(tester);
      await tester.tap(find.byKey(const Key('compose.ai')));
      await settle(tester);
      // Nothing is written without notes.
      await tester.tap(find.byKey(const Key('ai.write')));
      await settle(tester);
      expect(asked, isEmpty);
      await tester.enterText(find.byKey(const Key('ai.ask')), 'say yes');
      await settle(tester);
      await tester.tap(find.byKey(const Key('ai.write')));
      await answered(tester);
      expect(asked.single.$1, 'draft');
      expect(asked.single.$2, {
        'message_id': 'm0',
        'ask': 'say yes',
        'lang': 'en',
      });
      await tester.enterText(find.byKey(const Key('ai.text')), 'Yes!');
      await settle(tester);
      await tester.tap(find.byKey(const Key('ai.insert')));
      await settle(tester);
      final body = tester
          .widgetList<EditableText>(find.byType(EditableText))
          .map((e) => e.controller.text)
          .firstWhere((t) => t.startsWith('Yes!'));
      expect(body, contains('Original words'));
    });
  }

  test('numbers and links the user did not give are pointed out', () {
    for (final bad in [
      'Pay to IT60 X054 2811 1010 0000 0123 456 please',
      'IBAN XX00 EVIL 1234.',
      'see https://x.example/a',
      'write to a@x.example',
      'call 02 1234 5678 9',
    ]) {
      expect(bringsItsOwn(bad, 'say yes'), isTrue, reason: bad);
    }
    expect(bringsItsOwn('It costs 9,300 euro on 19/01/2027.', ''), isFalse);
    expect(
      bringsItsOwn('See https://x.example/a', 'add https://x.example/a'),
      isFalse,
    );
  });

  test('written text never becomes markup', () {
    const t = 'Hi <img src=x>\nyou\n\n![a](http://x.example/p.png)';
    final md = markdownToHtml(writtenText(t, BodyFormat.markdown));
    expect(md, isNot(contains('<img')));
    expect(md, contains('&lt;img src=x&gt;'));
    expect(
      writtenText('a <b>\nc\n\nd', BodyFormat.html),
      '<p>a &lt;b&gt;<br>\nc</p>\n<p>d</p>\n',
    );
    expect(writtenText(t, BodyFormat.plain), t);
  });
}
