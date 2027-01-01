import 'dart:async';
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/prefs/ui_prefs.dart';
import 'package:mailmux/features/compose/compose_draft.dart';
import 'package:mailmux/features/compose/compose_screen.dart';
import 'package:mailmux/features/compose/saved_texts.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late Map<String, dynamic> prefs;

  Future<void> open(WidgetTester tester, Widget page) async {
    await pumpApp(
      tester,
      size: const Size(390, 844),
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      initialPrefs: cachedPrefs(prefs),
      handler: (http.Request req) {
        if (req.url.path == '/api/v1/prefs') {
          if (req.method == 'PATCH') {
            prefs =
                mergePatch(prefs, jsonDecode(req.body))!
                    as Map<String, dynamic>;
          }
          return jsonResponse({'revision': 1, 'doc': prefs});
        }
        return switch (req.url.path) {
          '/api/v1/setup' => jsonResponse({'needs_setup': false}),
          '/api/v1/auth/me' => jsonResponse(meJson()),
          '/api/v1/accounts' => jsonResponse([accountJson()]),
          '/api/v1/mailboxes' => jsonResponse(<Object>[]),
          '/api/v1/threads' => jsonResponse(<Object>[]),
          _ => jsonResponse({'error': 'not found'}, 404),
        };
      },
    );
    unawaited(
      Navigator.of(tester.element(find.byType(Scaffold).first))
          .push(MaterialPageRoute<void>(builder: (_) => page)),
    );
    await settle(tester);
  }

  Map<String, dynamic> texts() =>
      (prefs['texts'] as Map<String, dynamic>?) ?? {};

  testWidgets('a text is added, removed and taken back', (tester) async {
    prefs = {};
    await open(tester, const SavedTextsScreen());
    expect(find.textContaining('No saved texts yet'), findsOneWidget);
    await tester.tap(find.byKey(const Key('texts.add')));
    await settle(tester);
    await tester.enterText(find.byKey(const Key('text.name')), 'Way here');
    await tester.enterText(find.byKey(const Key('text.text')), 'Turn left');
    await settle(tester);
    await tester.tap(find.byKey(const Key('text.save')));
    await settle(tester);
    expect(texts().values.single, {'name': 'Way here', 'text': 'Turn left'});

    await tester.tap(find.text('Way here'));
    await settle(tester);
    await tester.tap(find.byKey(const Key('text.delete')));
    await settle(tester);
    expect(texts(), isEmpty);
    await tester.tap(find.text('Undo'));
    await settle(tester);
    expect(texts(), hasLength(1));
  });

  testWidgets('more than the settings can hold is refused', (tester) async {
    prefs = {
      'texts': {
        for (var i = 0; i < 6; i++) 't$i': {'name': 'n$i', 'text': 'x' * 4000},
      },
    };
    await open(tester, const SavedTextsScreen());
    await tester.tap(find.byKey(const Key('texts.add')));
    await settle(tester);
    await tester.enterText(find.byKey(const Key('text.name')), 'more');
    await tester.enterText(find.byKey(const Key('text.text')), 'y' * 700);
    await settle(tester);
    await tester.tap(find.byKey(const Key('text.save')));
    await settle(tester);
    expect(find.textContaining('no room'), findsWidgets);
    expect(texts(), hasLength(6));
  });

  testWidgets('goes where the user was typing, filled in', (tester) async {
    prefs = {
      'texts': {
        'a': {'name': 'Bye', 'text': 'Write to {email}.'},
      },
    };
    await open(tester, const ComposeScreen(draft: ComposeDraft(body: 'AB')));
    final body = tester
        .widgetList<EditableText>(find.byType(EditableText))
        .map((e) => e.controller)
        .firstWhere((c) => c.text.startsWith('AB'));
    body.selection = const TextSelection.collapsed(offset: 1);
    await settle(tester);
    await tester.tap(find.byKey(const Key('compose.texts')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('text.a')));
    await settle(tester);
    expect(body.text, startsWith('AWrite to me@example.com.B'));
  });

  testWidgets('its subject and its blanks', (tester) async {
    prefs = {
      'texts': {
        'a': {
          'name': 'Return',
          'subject': 'Return of {order number}',
          'text': 'I send back {order number}: {reason}. {name}',
        },
      },
    };
    await open(tester, const ComposeScreen(draft: ComposeDraft()));
    await tester.tap(find.byKey(const Key('compose.texts')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('text.a')));
    await settle(tester);
    expect(find.byKey(const Key('blank.name')), findsNothing);
    await tester.enterText(find.byKey(const Key('blank.order number')), '42');
    await tester.enterText(find.byKey(const Key('blank.reason')), 'too big');
    await tester.tap(find.byKey(const Key('blank.done')));
    await settle(tester);
    final texts = tester
        .widgetList<EditableText>(find.byType(EditableText))
        .map((e) => e.controller.text);
    expect(texts, contains('Return of 42'));
    expect(
      texts.where((t) => t.startsWith('I send back 42: too big. ')),
      isNotEmpty,
    );
  });

  testWidgets('no button without any', (tester) async {
    prefs = {};
    await open(tester, const ComposeScreen(draft: ComposeDraft()));
    expect(find.byKey(const Key('compose.texts')), findsNothing);
  });
}
