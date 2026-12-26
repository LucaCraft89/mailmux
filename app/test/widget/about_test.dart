import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/core/providers.dart';
import 'package:mailmux/core/storage/credential_store.dart';
import 'package:mailmux/features/settings/about.dart';
import 'package:mailmux/l10n/l10n.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  testWidgets('settings name the version, the source and the licences', (
    tester,
  ) async {
    await tester.pumpWidget(
      ProviderScope(
        overrides: [
          credentialStoreProvider.overrideWithValue(MemoryCredentialStore()),
        ],
        child: const MaterialApp(
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          home: Scaffold(body: AboutPanel()),
        ),
      ),
    );
    await tester.pump();
    expect(find.text('Version development'), findsOneWidget);
    expect(find.byKey(const Key('about.source')), findsOneWidget);
    await tester.tap(find.byKey(const Key('about.licences')));
    await tester.pumpAndSettle();
    expect(find.byType(LicensePage), findsOneWidget);
  });
}
