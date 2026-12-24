import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/features/mail/message_text.dart';
import 'package:mailmux/l10n/l10n.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  Future<void> show(WidgetTester tester, {bool fold = true}) =>
      tester.pumpWidget(
        MaterialApp(
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          home: Scaffold(
            body: MessageText(
              html: null,
              text: 'Yes.\n\nOn Friday, Anna wrote:\n> Shall we?',
              highlight: const ['yes', 'shall'],
              fold: fold,
            ),
          ),
        ),
      );
  String shown(WidgetTester tester) => tester
      .widget<SelectableText>(find.byType(SelectableText))
      .textSpan!
      .toPlainText();

  testWidgets('quoted text is folded until asked for', (tester) async {
    await show(tester);
    expect(shown(tester), 'Yes.');
    await tester.tap(find.text('Show quoted text'));
    await tester.pump();
    expect(shown(tester), contains('> Shall we?'));
    await tester.tap(find.text('Hide quoted text'));
    await tester.pump();
    expect(shown(tester), 'Yes.');
  });

  testWidgets('a forward is shown whole', (tester) async {
    await show(tester, fold: false);
    expect(shown(tester), contains('> Shall we?'));
    expect(find.text('Show quoted text'), findsNothing);
  });
}
