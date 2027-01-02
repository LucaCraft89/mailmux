import 'package:flutter/semantics.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/core/widgets/named_control.dart';
import 'package:mailmux/features/compose/recipient_field.dart';
import 'package:mailmux/l10n/gen/app_localizations.dart';
import 'package:material_ui/material_ui.dart';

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
}
