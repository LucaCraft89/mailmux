import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/features/mail/certified_mail.dart';
import 'package:mailmux/l10n/gen/app_localizations.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  Future<void> show(WidgetTester tester, Map<String, dynamic> j) async {
    await tester.pumpWidget(
      MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        home: Scaffold(
          body: CertifiedCard(
            certified: CertifiedMail.fromJson(j),
            messageId: 'm1',
            envelope: const [],
            scanned: false,
            signature: const Text('who signed it'),
          ),
        ),
      ),
    );
    await settle(tester, 2);
  }

  testWidgets('the envelope opens', (tester) async {
    await show(tester, {
      'kind': 'message',
      'part': 4,
      'note': 'Il messaggio',
      'verified': true,
      'attachments': <Object>[],
    });
    expect(find.text('Certified mail (PEC)'), findsOneWidget);
    expect(find.textContaining('is valid'), findsOneWidget);
    expect(find.text('Il messaggio'), findsNothing);
    await tester.tap(find.byKey(const Key('certified.envelope')));
    await settle(tester, 2);
    expect(find.text('Il messaggio'), findsOneWidget);
    expect(find.text('who signed it'), findsOneWidget);
  });

  testWidgets('without a valid signature it only claims to be', (tester) async {
    await show(tester, {'kind': 'message', 'part': 3, 'verified': false});
    expect(find.text('Certified mail (PEC)'), findsNothing);
    expect(find.text('Claims to be certified mail (PEC)'), findsOneWidget);
  });

  testWidgets('receipts, also ones to come', (tester) async {
    await show(tester, {'kind': 'not_delivered', 'part': 4, 'verified': false});
    expect(find.text('PEC: not delivered'), findsOneWidget);
    expect(find.textContaining('could not be confirmed'), findsOneWidget);
    expect(find.byKey(const Key('certified.envelope')), findsNothing);
    await show(tester, {'kind': 'something_new'});
    expect(find.text('PEC receipt'), findsOneWidget);
  });
}
