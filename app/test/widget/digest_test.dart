import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/prefs/ui_prefs.dart';
import 'package:mailmux/features/ai/digest.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<(String, Map<String, dynamic>)> sent;
  late Map<String, dynamic> state;
  late Map<String, dynamic> prefs;
  late bool own;

  Map<String, dynamic> source(String id, {bool suspicious = false}) => {
    'thread_id': id,
    'subject': 'Subject $id',
    'from': 'From $id',
    'suspicious': suspicious,
  };

  setUp(() {
    sent = [];
    prefs = {};
    own = true;
    state = {
      'next_at': null,
      'making': false,
      'error': null,
      'made_at': '2026-12-24T06:00:00Z',
      'seen': false,
      'digest': {
        'days': 1,
        'lines': [
          {
            'text': 'Anna asks for the report by Friday.',
            'about': [source('t1')],
          },
        ],
        'rest': [source('t2', suspicious: true)],
        'more': 2,
        'other': {'promotions': 3},
        'model': 'gemma',
        'host': 'ollama',
        'own': true,
      },
    };
  });

  http.Response route(http.Request req) {
    final p = req.url.path.replaceFirst('/api/v1', '');
    if (p == '/prefs') {
      if (req.method == 'PATCH') {
        prefs =
            mergePatch(prefs, jsonDecode(req.body))! as Map<String, dynamic>;
      }
      return jsonResponse({'revision': 1, 'doc': prefs});
    }
    if (p.startsWith('/ai/digest') && req.method != 'GET') {
      final body = req.body.isEmpty
          ? <String, dynamic>{}
          : jsonDecode(req.body) as Map<String, dynamic>;
      sent.add(('${req.method} $p', body));
      switch ('${req.method} $p') {
        case 'POST /ai/digest/seen':
          state['seen'] = true;
        case 'POST /ai/digest':
          state['making'] = true;
        case 'PUT /ai/digest/daily':
          state['next_at'] = body['next_at'];
        case 'DELETE /ai/digest/daily':
          state['next_at'] = null;
      }
      return jsonResponse({'ok': true});
    }
    return switch (p) {
      '/setup' => jsonResponse({'needs_setup': false}),
      '/auth/me' => jsonResponse(meJson()),
      '/accounts' => jsonResponse([accountJson()]),
      '/ai/digest' => jsonResponse(state),
      '/ai' => jsonResponse({
        'model': 'gemma',
        'host': own ? 'ollama' : 'api.example.com',
        'own': own,
      }),
      '/threads/t1' => jsonResponse(<Object>[]),
      _ => jsonResponse(<Object>[]),
    };
  }

  Future<void> start(WidgetTester tester, {Size? size}) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
      size: size ?? const Size(1400, 900),
    );
    await settle(tester);
  }

  testWidgets('a new digest is announced, shown and opened from', (
    tester,
  ) async {
    await start(tester, size: const Size(400, 850));
    await tester.tap(find.byKey(const Key('banner.digest.open')));
    await settle(tester);
    expect(
      find.byWidgetPredicate(
        (w) =>
            w is SelectableText &&
            w.data == 'Anna asks for the report by Friday.',
      ),
      findsOneWidget,
    );
    expect(sent.map((s) => s.$1), ['POST /ai/digest/seen']);
    // What the model left out, and what it did not get.
    expect(find.text('New, but not in the digest'), findsOneWidget);
    expect(find.textContaining('looks dangerous'), findsOneWidget);
    await tester.scrollUntilVisible(
      find.byKey(const Key('digest.other')),
      200,
      scrollable: find
          .descendant(
            of: find.byType(DigestScreen),
            matching: find.byType(Scrollable),
          )
          .first,
    );
    expect(find.textContaining('Promotions 3'), findsOneWidget);
    await tester.tap(find.byKey(const Key('digest.source.t2')));
    await settle(tester);
    expect(find.text('Subject t2'), findsWidgets);
  });

  testWidgets('is asked for and made every day, after a yes', (tester) async {
    own = false;
    state = {'making': false, 'seen': true};
    await start(tester);
    final entry = find.byKey(const Key('drawer.digest'));
    await tester.ensureVisible(entry);
    await settle(tester);
    await tester.tap(entry);
    await settle(tester);
    await tester.tap(find.text('Last 7 days'));
    await tester.tap(find.byKey(const Key('digest.write')));
    await settle(tester);
    expect(find.textContaining('up to 30 conversations'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await settle(tester);
    expect(sent, isEmpty);
    await tester.tap(find.byKey(const Key('digest.write')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('ai.agree')));
    await settle(tester);
    expect(sent.single.$1, 'POST /ai/digest');
    expect(sent.single.$2, {
      'days': 7,
      'lang': 'en',
      'host': 'api.example.com',
    });
    expect(find.byKey(const Key('digest.making')), findsOneWidget);

    await tester.tap(find.byKey(const Key('digest.daily')));
    await settle(tester);
    expect(sent.last.$1, 'PUT /ai/digest/daily');
    final at = DateTime.parse(sent.last.$2['next_at'] as String).toLocal();
    expect((at.hour, at.minute), (7, 0));
    expect((prefs['ai'] as Map)['digestMinute'], 420);
    expect(find.byKey(const Key('digest.time')), findsOneWidget);
    await tester.tap(find.byKey(const Key('digest.daily')));
    await settle(tester);
    expect(sent.last.$1, 'DELETE /ai/digest/daily');

    state = {'making': false, 'seen': true, 'error': 'ai_unreachable'};
    await tester.pump(const Duration(seconds: 6));
    await settle(tester);
    expect(find.byKey(const Key('digest.error')), findsOneWidget);
  });

  test('the next time of day', () {
    final now = DateTime(2026, 12, 31, 7, 30);
    expect(nextAt(450, now: now), DateTime(2027, 1, 1, 7, 30));
    expect(nextAt(451, now: now), DateTime(2026, 12, 31, 7, 31));
  });
}
