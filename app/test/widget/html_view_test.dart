import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/core/providers.dart';
import 'package:mailmux/core/storage/credential_store.dart';
import 'package:mailmux/features/mail/html_view.dart';
import 'package:mailmux/features/theme/theme_controller.dart';
import 'package:mailmux/l10n/l10n.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

void main() {
  testWidgets('a box higher than the mail does not stretch it', (tester) async {
    SharedPreferences.setMockInitialValues({});
    final prefs = await SharedPreferences.getInstance();
    await tester.pumpWidget(
      ProviderScope(
        overrides: [
          sharedPreferencesProvider.overrideWithValue(prefs),
          credentialStoreProvider.overrideWithValue(MemoryCredentialStore({})),
        ],
        child: MaterialApp(
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          home: Scaffold(
            body: SingleChildScrollView(
              child: ConstrainedBox(
                constraints: const BoxConstraints(minHeight: 500),
                child: const MailHtmlView(html: '<p>Hello</p>', text: 'Hello'),
              ),
            ),
          ),
        ),
      ),
    );
    // Its height is a guess until something draws it, which no test does.
    expect(tester.getSize(find.byType(MailHtmlView)).height, 500);
    expect(tester.getSize(find.byKey(const Key('mail.aside'))).height, 160);
    await tester.pumpWidget(const SizedBox());
    await tester.pump(const Duration(seconds: 5));
  });
}
