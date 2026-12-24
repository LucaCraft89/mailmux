import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/assistants/assistant_link.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

class FakeLink implements AssistantLink {
  @override
  String? pending = 'r1';
  String? left;
  @override
  void done() => pending = null;
  @override
  void leave(String url) => left = url;
}

void main() {
  late Object? body;
  late bool gone;
  late FakeLink link;
  late String? to;

  setUp(() {
    body = null;
    gone = false;
    to = 'claude.ai';
    link = FakeLink();
  });

  http.Response handler(http.Request r) {
    switch ((r.method, r.url.path.replaceFirst('/api/v1', ''))) {
      case (_, '/setup'):
        return jsonResponse({'needs_setup': false});
      case (_, '/auth/me'):
        return jsonResponse(meJson());
      case (_, '/accounts'):
        return jsonResponse([accountJson()]);
      case (_, '/agents/requests/r1') when gone:
        return jsonResponse({'error': 'not found'}, 404);
      case ('GET', '/agents/requests/r1'):
        return jsonResponse({'name': 'Claude', 'to': to});
      case ('POST', '/agents/requests/r1'):
        body = jsonDecode(r.body);
        return jsonResponse({'url': 'https://claude.ai/cb?code=c'});
      case ('DELETE', '/agents/requests/r1'):
        return jsonResponse({'url': 'https://claude.ai/cb?error=x'});
      default:
        return jsonResponse(<Object>[]);
    }
  }

  Future<void> open(WidgetTester tester, {bool loggedIn = true}) => pumpApp(
    tester,
    handler: handler,
    stored: {
      'server_url': 'https://mail.example.com',
      if (loggedIn) 'session_token': 't',
    },
    overrides: [assistantLinkProvider.overrideWithValue(link)],
  );

  testWidgets('allowing goes back with a code', (tester) async {
    await open(tester);
    await settle(tester);
    expect(find.text('Give Claude access to your mail?'), findsOneWidget);
    expect(find.textContaining('goes to claude.ai.'), findsOneWidget);
    await tester.tap(find.byKey(const Key('agents.save')));
    await settle(tester);
    expect(body, {
      'name': 'Claude',
      'account_ids': null,
      'label_ids': null,
      'can_change': false,
    });
    expect(link.left, 'https://claude.ai/cb?code=c');
    expect(link.pending, isNull);
  });

  testWidgets('cancelling tells the assistant', (tester) async {
    to = null;
    await open(tester);
    await settle(tester);
    expect(find.textContaining('program on this computer'), findsOneWidget);
    await tester.tap(find.byKey(const Key('agents.cancel')));
    await settle(tester);
    expect(body, isNull);
    expect(link.left, 'https://claude.ai/cb?error=x');
    expect(link.pending, isNull);
  });

  testWidgets('an old request is dropped', (tester) async {
    gone = true;
    await open(tester);
    await settle(tester);
    expect(find.textContaining('no longer valid'), findsOneWidget);
    expect(link.left, isNull);
    expect(link.pending, isNull);
    await tester.pump(const Duration(seconds: 10));
  });

  testWidgets('waits until the user signed in', (tester) async {
    await open(tester, loggedIn: false);
    await settle(tester);
    expect(find.byKey(const Key('agents.save')), findsNothing);
    expect(link.pending, 'r1');
  });
}
