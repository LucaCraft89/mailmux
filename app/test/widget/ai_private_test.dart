import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/api/api_error.dart';
import 'package:mailmux/features/ai/ai.dart';
import 'package:mailmux/features/settings/ai_private_screen.dart';
import 'package:mailmux/l10n/gen/app_localizations_en.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  testWidgets('people, labels and accounts are saved at once', (tester) async {
    var now = <String, dynamic>{
      'account_ids': <Object>[],
      'label_ids': <Object>[],
      'people': ['@clinic.example'],
    };
    http.Response route(http.Request req) {
      final p = req.url.path.replaceFirst('/api/v1', '');
      if (p == '/ai/private' && req.method == 'PUT') {
        final to = jsonDecode(req.body) as Map<String, dynamic>;
        if ((to['people'] as List).contains('nobody')) {
          return jsonResponse({'error': 'not an address'}, 400);
        }
        now = to;
      }
      return switch (p) {
        '/ai/private' => jsonResponse(now),
        '/labels' => jsonResponse([
          {'id': 'l1', 'name': 'Health', 'color': null},
        ]),
        '/setup' => jsonResponse({'needs_setup': false}),
        '/auth/me' => jsonResponse(meJson()),
        '/accounts' => jsonResponse([
          {
            ...accountJson(),
            'aliases': ['shop@example.com'],
          },
        ]),
        '/ai' => jsonResponse({'model': 'qwen', 'host': 'ollama', 'own': true}),
        '/ai/digest' => jsonResponse({'making': false, 'seen': true}),
        '/prefs' => jsonResponse({'revision': 1, 'doc': <String, dynamic>{}}),
        _ => jsonResponse(<Object>[]),
      };
    }

    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
      size: const Size(1200, 1400),
    );
    await settle(tester);
    tester
        .state<NavigatorState>(find.byType(Navigator).last)
        .push(MaterialPageRoute<void>(builder: (_) => const AiPrivateScreen()))
        .ignore();
    await settle(tester);
    expect(find.byKey(const Key('aiPrivate.own')), findsOneWidget);
    expect(find.text('@clinic.example'), findsOneWidget);

    await tester.tap(find.byKey(const Key('aiPrivate.label.l1')));
    await settle(tester);
    expect(now['label_ids'], ['l1']);
    expect(now['people'], ['@clinic.example']);

    final who = find.byKey(const Key('aiPrivate.who'));
    await tester.enterText(who, 'nobody');
    await tester.tap(find.byKey(const Key('aiPrivate.add')));
    await settle(tester);
    expect(now['people'], ['@clinic.example']);
    expect(find.textContaining('That is no address'), findsOneWidget);

    await tester.enterText(who, 'anna@x.example');
    await tester.tap(find.byKey(const Key('aiPrivate.add')));
    await settle(tester);
    expect(now['people'], ['@clinic.example', 'anna@x.example']);
    await tester.tap(
      find.descendant(
        of: find.byKey(const Key('aiPrivate.person.@clinic.example')),
        matching: find.byIcon(Icons.close),
      ),
    );
    await settle(tester);
    expect(now['people'], ['anna@x.example']);

    // A single address of an account.
    final alias = find.byKey(const Key('aiPrivate.address.shop@example.com'));
    await tester.ensureVisible(alias);
    await settle(tester);
    await tester.tap(alias);
    await settle(tester);
    expect(now['people'], ['anna@x.example', 'shop@example.com']);
    expect(tester.widget<CheckboxListTile>(alias).value, isTrue);
    expect(
      find.byKey(const Key('aiPrivate.person.shop@example.com')),
      findsNothing,
    );
    await tester.tap(alias);
    await settle(tester);
    expect(now['people'], ['anna@x.example']);
  });

  test('the refusal says where to change it', () {
    expect(
      describeAiError(AppLocalizationsEn(), const AiException('ai_private')),
      contains('Keep mail from AI'),
    );
  });
}
