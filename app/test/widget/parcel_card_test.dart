import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/features/mail/parcel_card.dart';
import 'package:mailmux/l10n/gen/app_localizations.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  test('takes only links that can be opened safely', () {
    Parcel? of(String url) =>
        Parcel.fromJson({'carrier': 'UPS', 'number': '1', 'url': url});
    expect(of('https://www.ups.com/track?tracknum=1')?.url.host, 'www.ups.com');
    expect(of('javascript:alert(1)'), isNull);
    expect(of('http://www.ups.com/'), isNull);
    expect(of(''), isNull);
  });

  testWidgets('lists each parcel on a phone with large text', (tester) async {
    tester.view.physicalSize = const Size(320, 640);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        builder: (context, child) =>
            MediaQuery.withClampedTextScaling(minScaleFactor: 2, child: child!),
        home: Scaffold(
          body: SingleChildScrollView(
            child: ParcelCard(
              parcels: [
                for (final n in [
                  '1Z999AA10123456784',
                  '9400100000000000000006',
                ])
                  Parcel.fromJson({
                    'carrier': 'Poste Italiane',
                    'number': n,
                    'url': 'https://www.poste.it/$n',
                  })!,
              ],
            ),
          ),
        ),
      ),
    );
    expect(find.text('Parcel with Poste Italiane'), findsNWidgets(2));
    expect(find.text('Track'), findsNWidgets(2));
    expect(tester.takeException(), isNull);
  });
}
