import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../core/prefs/ui_prefs.dart';
import '../mail/mail_view.dart';
import '../theme/theme_settings.dart' show hexOf, parseHex;
import 'accounts_controller.dart';

/// How the mail list shows which of the user's addresses a conversation is
/// for: any of these together, or none.
enum MarkStyle {
  /// A bar along the start of the row.
  bar,

  /// Colour that fades out from the start of the row.
  fade,

  /// A dot on the sender's picture.
  dot,
}

const defaultMarks = {MarkStyle.bar, MarkStyle.fade};

const _stylePath = ['marks', 'style'];
const _colorsPath = ['marks', 'colors'];

/// Synced across the user's devices.
final markStyleProvider = Provider<Set<MarkStyle>>((ref) {
  final v = ref.watch(uiPrefsProvider.select((p) => p.at(_stylePath)));
  if (v is! List) return defaultMarks;
  return {
    for (final s in MarkStyle.values)
      if (v.contains(s.name)) s,
  };
});

void toggleMark(WidgetRef ref, MarkStyle mark, bool on) {
  final style = {...ref.read(markStyleProvider)};
  on ? style.add(mark) : style.remove(mark);
  ref
      .read(uiPrefsProvider.notifier)
      .set(
        _stylePath,
        setEquals(style, defaultMarks)
            ? null
            : [
                for (final s in MarkStyle.values)
                  if (style.contains(s)) s.name,
              ],
      );
}

/// The colours the user picked, by address.
final pickedColorsProvider = Provider<Map<String, Color>>((ref) {
  final v = ref.watch(uiPrefsProvider.select((p) => p.at(_colorsPath)));
  if (v is! Map) return const {};
  return {for (final e in v.entries) '${e.key}': ?_color(e.value)};
});

Color? _color(Object? v) => switch (v is String ? parseHex(v) : null) {
  final int c => Color(c),
  null => null,
};

/// Null: back to the usual one.
void setAddressColor(WidgetRef ref, String address, Color? color) =>
    ref.read(uiPrefsProvider.notifier).set([
      ..._colorsPath,
      address.toLowerCase(),
    ], color == null ? null : hexOf(color.toARGB32()));

/// The colour of each of the user's addresses.
@immutable
class AddressColors {
  const AddressColors(this._of);
  final Map<GroupAddress, Color> _of;

  /// [address] null: the account's main one.
  Color of(Account account, [String? address]) =>
      _of[(
        accountId: account.id,
        address: (address ?? account.email).toLowerCase(),
      )] ??
      _of[(accountId: account.id, address: account.email.toLowerCase())] ??
      Color(account.colorValue);
}

final addressColorsProvider = Provider<AddressColors>((ref) {
  final accounts = ref.watch(accountsProvider).value ?? const <Account>[];
  final picked = ref.watch(pickedColorsProvider);
  final out = <GroupAddress, Color>{};
  final used = {
    ...picked.values,
    for (final a in accounts)
      if (a.color != null) Color(a.colorValue),
  };
  // No two alike as long as there are colours. The accounts choose first.
  void give(Account a, String address, int usual, {bool fixed = false}) {
    var c = picked[address] ?? Color(usual);
    if (!picked.containsKey(address) && !fixed && used.contains(c)) {
      c =
          accountPalette
              .map(Color.new)
              .where((x) => !used.contains(x))
              .firstOrNull ??
          c;
    }
    used.add(c);
    out[(accountId: a.id, address: address)] = c;
  }

  for (final a in accounts) {
    give(a, a.email.toLowerCase(), a.colorValue, fixed: a.color != null);
  }
  for (final a in accounts) {
    for (final x in a.aliases) {
      give(a, x, colorForId(x));
    }
  }
  return AddressColors(out);
});

/// Whether [view] can hold mail for more than one of the user's addresses.
final mixesAddressesProvider = Provider.autoDispose.family<bool, MailView>((
  ref,
  view,
) {
  if (view.address != null) return false;
  final accounts = ref.watch(accountsProvider).value ?? const <Account>[];
  final group = ref.watch(accountGroupByIdProvider)[view.groupId];
  var n = 0;
  for (final a in accounts) {
    if (view.accountId != null && a.id != view.accountId) continue;
    if (view.groupId != null && !(group?.accountIds.contains(a.id) ?? false)) {
      continue;
    }
    n += 1 + a.aliases.length;
  }
  return n + (group?.addresses.length ?? 0) > 1;
});

/// The marks of a row, behind what it shows.
class AddressMark extends StatelessWidget {
  const AddressMark({
    super.key,
    required this.color,
    required this.style,
    required this.child,
  });
  final Color? color;
  final Set<MarkStyle> style;
  final Widget child;

  static const barWidth = 4.0;
  static const fadeWidth = 96.0;

  @override
  Widget build(BuildContext context) {
    final c = color;
    if (c == null) return child;
    final dark = Theme.of(context).brightness == Brightness.dark;
    return Stack(
      children: [
        if (style.contains(MarkStyle.fade))
          PositionedDirectional(
            start: 0,
            top: 0,
            bottom: 0,
            width: fadeWidth,
            child: DecoratedBox(
              decoration: BoxDecoration(
                gradient: LinearGradient(
                  begin: AlignmentDirectional.centerStart,
                  end: AlignmentDirectional.centerEnd,
                  colors: [
                    c.withValues(alpha: dark ? 0.38 : 0.28),
                    c.withValues(alpha: 0),
                  ],
                ),
              ),
            ),
          ),
        child,
        if (style.contains(MarkStyle.bar))
          PositionedDirectional(
            start: 0,
            top: 0,
            bottom: 0,
            width: barWidth,
            child: ColoredBox(color: c),
          ),
      ],
    );
  }
}
