import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../core/motion/motion.dart';
import '../../l10n/l10n.dart';
import '../mail/tabs.dart';
import 'accounts_controller.dart';
import 'address_marks.dart';

/// Whether the server knows single addresses everywhere and not only in
/// groups.
final singleAddressesProvider = Provider.autoDispose<bool>(
  (ref) => ref.watch(tabsProvider).value?.quiet != null,
);

/// The addresses of an account, the main one first.
List<GroupAddress> addressesOf(Account a) => [
  for (final e in [a.email.toLowerCase(), ...a.aliases])
    (accountId: a.id, address: e),
];

/// Whole accounts, and single addresses of others.
typedef Picked = ({Set<String> accounts, Set<GroupAddress> addresses});

/// Chooses accounts or single addresses of them.
class AddressPicker extends ConsumerStatefulWidget {
  const AddressPicker({
    super.key,
    required this.name,
    required this.picked,
    required this.onChanged,
    this.elsewhere = const {},
    this.single = true,
    this.mainHint = true,
  });

  /// Its rows have the keys `name.account.{id}` and `name.address.{address}`.
  final String name;
  final Picked picked;
  final ValueChanged<Picked> onChanged;

  /// Addresses that belong somewhere else, also when their account is picked.
  final Set<GroupAddress> elsewhere;

  /// Offers single addresses.
  final bool single;

  /// Says that mail naming no address counts for the main one.
  final bool mainHint;

  @override
  ConsumerState<AddressPicker> createState() => _AddressPickerState();
}

class _AddressPickerState extends ConsumerState<AddressPicker> {
  /// Accounts whose addresses are shown, when the user opened or closed them.
  final _open = <String, bool>{};

  /// With what was tapped since the last frame.
  late Picked _now = widget.picked;

  @override
  void didUpdateWidget(AddressPicker old) {
    super.didUpdateWidget(old);
    _now = widget.picked;
  }

  void _pick(Picked p) {
    _now = p;
    widget.onChanged(p);
  }

  void _pickAccount(Account a, bool on) {
    final p = _now;
    _pick((
      accounts: on ? {...p.accounts, a.id} : ({...p.accounts}..remove(a.id)),
      addresses: p.addresses.difference(addressesOf(a).toSet()),
    ));
  }

  void _pickAddress(Account a, GroupAddress address, bool on) {
    final p = _now;
    final all = addressesOf(a).toSet();
    final whole = p.accounts.contains(a.id);
    // Back from where it was; the account stays.
    if (whole && on) {
      return _pick((
        accounts: p.accounts,
        addresses: {...p.addresses, address},
      ));
    }
    final addresses = {
      ...p.addresses,
      if (whole) ...all.difference(widget.elsewhere),
      if (on) address,
    };
    if (!on) addresses.remove(address);
    // All of them: the account, with addresses it gets later.
    if (addresses.containsAll(all)) return _pickAccount(a, true);
    _pick((accounts: {...p.accounts}..remove(a.id), addresses: addresses));
  }

  List<Widget> _account(AppLocalizations l, Account a) {
    final cs = Theme.of(context).colorScheme;
    final all = addressesOf(a);
    final p = widget.picked;
    final whole = p.accounts.contains(a.id);
    final some = all.any(p.addresses.contains);
    final several = widget.single && all.length > 1;
    final open = several && (_open[a.id] ?? (some || all.length <= 6));
    return [
      Row(
        children: [
          Expanded(
            child: CheckboxListTile(
              key: Key('${widget.name}.account.${a.id}'),
              contentPadding: EdgeInsets.zero,
              controlAffinity: ListTileControlAffinity.leading,
              tristate: some,
              value: whole ? true : (some ? null : false),
              onChanged: (_) => _pickAccount(a, !whole),
              title: Row(
                children: [
                  Flexible(
                    child: Text(a.label, overflow: TextOverflow.ellipsis),
                  ),
                  const SizedBox(width: 8),
                  Icon(
                    Icons.circle,
                    size: 12,
                    color: ref.watch(addressColorsProvider).of(a),
                  ),
                ],
              ),
              subtitle: several
                  ? Text(l.groupAddressCount(all.length))
                  : a.label == a.email
                  ? null
                  : Text(a.email, overflow: TextOverflow.ellipsis),
            ),
          ),
          if (several)
            MotionIconButton(
              key: Key('${widget.name}.open.${a.id}'),
              tooltip: open ? l.groupHideAddresses : l.groupShowAddresses,
              icon: open ? Icons.expand_less : Icons.expand_more,
              onPressed: () => setState(() => _open[a.id] = !open),
            ),
        ],
      ),
      if (open) ...[
        for (final x in all)
          CheckboxListTile(
            key: Key('${widget.name}.address.${x.address}'),
            contentPadding: const EdgeInsetsDirectional.only(start: 32),
            controlAffinity: ListTileControlAffinity.leading,
            dense: true,
            value:
                p.addresses.contains(x) ||
                (whole && !widget.elsewhere.contains(x)),
            onChanged: (v) => _pickAddress(a, x, v == true),
            title: Text(x.address, overflow: TextOverflow.ellipsis),
          ),
        if (widget.mainHint && !whole && p.addresses.contains(all.first))
          Padding(
            padding: const EdgeInsetsDirectional.only(start: 40, bottom: 8),
            child: Text(
              l.groupMainHint(a.email),
              style: Theme.of(context).textTheme.bodySmall
                  ?.copyWith(color: cs.onSurfaceVariant),
            ),
          ),
      ],
    ];
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final accounts = ref.watch(accountsProvider).value ?? const <Account>[];
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [for (final a in accounts) ..._account(l, a)],
    );
  }
}
