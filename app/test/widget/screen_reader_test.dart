import 'package:flutter/semantics.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/core/toast/toast.dart';
import 'package:mailmux/core/widgets/named_control.dart';
import 'package:mailmux/features/compose/recipient_field.dart';
import 'package:mailmux/l10n/gen/app_localizations.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  testWidgets('a field for addresses and a switch have names', (tester) async {
    final to = RecipientController(['bea@friends.example']);
    addTearDown(to.dispose);
    var on = false;
    await tester.pumpWidget(
      MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        home: Scaffold(
          body: Column(
            children: [
              RecipientField(controller: to, label: 'To'),
              NamedControl(
                name: 'Archive',
                child: Switch(value: on, onChanged: (v) => on = v),
              ),
            ],
          ),
        ),
      ),
    );
    final field = tester.getSemantics(find.byType(TextField));
    expect(field.getSemanticsData().label, 'To');
    expect(field.getSemanticsData().flagsCollection.isTextField, isTrue);
    final s = tester.getSemantics(find.byType(Switch));
    expect(s.getSemanticsData().label, 'Archive');
    expect(s.getSemanticsData().hasAction(SemanticsAction.tap), isTrue);
    // Typing still works through it.
    await tester.enterText(find.byType(TextField), 'tom@friends.example,');
    await tester.pump();
    expect(to.items, hasLength(2));
  });

  testWidgets('whatever can be tapped has a name', (tester) async {
    final handle = tester.ensureSemantics();
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: (req) => switch (req.url.path.replaceFirst('/api/v1', '')) {
        '/setup' => jsonResponse({'needs_setup': false}),
        '/auth/me' => jsonResponse(meJson()),
        '/accounts' => jsonResponse([accountJson()]),
        '/mailboxes' => jsonResponse(<Object>[]),
        '/threads' => jsonResponse([threadJson('t0', 'Hello')]),
        _ => jsonResponse({'error': 'not found'}, 404),
      },
    );
    await expectLater(tester, meetsGuideline(labeledTapTargetGuideline));

    // Folded toasts do not make one button of the window.
    final toasts = tester.element(find.byKey(const Key('select.t0'))).toasts;
    toasts.show('one', sticky: true);
    toasts.show('two', sticky: true);
    await settle(tester);
    await expectLater(tester, meetsGuideline(labeledTapTargetGuideline));

    // Nor does what is behind a composer in full size.
    await tester.tap(find.byKey(const Key('fab.compose')));
    await settle(tester);
    await tester.tap(
      find.byWidgetPredicate(
        (w) => '${w.key}'.contains('composer.fullscreen.'),
      ),
    );
    await settle(tester);
    expect(find.byKey(const Key('composer.scrim')), findsOneWidget);
    await expectLater(tester, meetsGuideline(labeledTapTargetGuideline));
    expect(find.semantics.byLabel(RegExp('Hello')), findsNothing);
    handle.dispose();
  });
}
