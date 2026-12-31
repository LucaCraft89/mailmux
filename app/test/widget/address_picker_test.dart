import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/features/accounts/address_picker.dart';
import 'package:mailmux/features/accounts/accounts_controller.dart';
import 'package:mailmux/features/accounts/address_marks.dart';
import 'package:mailmux/l10n/l10n.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

class _Accounts extends AccountsController {
  @override
  Future<List<Account>> build() async => [
    Account.fromJson({
      ...accountJson(),
      'aliases': ['shop@example.com', 'club@example.com'],
    }),
  ];
}

void main() {
  const shop = (accountId: accountId, address: 'shop@example.com');
  const club = (accountId: accountId, address: 'club@example.com');
  const main = (accountId: accountId, address: 'me@example.com');

  testWidgets('an address that belongs elsewhere comes back on its own', (
    tester,
  ) async {
    late Picked now;
    Future<void> show(Picked picked) async {
      now = picked;
      await tester.pumpWidget(
        ProviderScope(
          key: UniqueKey(),
          overrides: [
            accountsProvider.overrideWith(_Accounts.new),
            addressColorsProvider.overrideWithValue(
              const AddressColors({}, {}),
            ),
          ],
          child: MaterialApp(
            localizationsDelegates: AppLocalizations.localizationsDelegates,
            home: Scaffold(
              body: AddressPicker(
                name: 'x',
                picked: picked,
                elsewhere: const {shop},
                onChanged: (p) => now = p,
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
    }

    Finder row(GroupAddress a) => find.byKey(Key('x.address.${a.address}'));
    bool? ticked(GroupAddress a) =>
        tester.widget<CheckboxListTile>(row(a)).value;
    const whole = (accounts: {accountId}, addresses: <GroupAddress>{});

    await show(whole);
    expect((ticked(main), ticked(shop)), (true, false));
    await tester.tap(row(shop));
    expect(now.accounts, {accountId});
    expect(now.addresses, {shop});

    // One less: the others, without what is elsewhere.
    await show(whole);
    await tester.tap(row(club));
    expect(now.accounts, isEmpty);
    expect(now.addresses, {main});
  });
}
