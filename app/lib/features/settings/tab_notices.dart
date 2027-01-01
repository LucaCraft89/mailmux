import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../auth/session_controller.dart';
import '../mail/inbox_tabs.dart';
import '../mail/tabs.dart';
import 'quiet_accounts.dart';
import 'rules_screen.dart';
import 'settings_layout.dart';

/// Which inbox tabs notify. Nothing on a server without the choice.
class TabNotices extends ConsumerStatefulWidget {
  const TabNotices({super.key});

  @override
  ConsumerState<TabNotices> createState() => _TabNoticesState();
}

class _TabNoticesState extends ConsumerState<TabNotices> {
  /// Being saved: how they will be.
  final _saving = <String, bool>{};

  Future<void> _set(String tab, bool on) async {
    final l = context.l10n;
    final toasts = context.toasts;
    setState(() => _saving[tab] = on);
    try {
      await ref.read(apiProvider).setTabQuiet(tab, !on);
      if (mounted) {
        ref.invalidate(tabsProvider);
        await ref.read(tabsProvider.future);
      }
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
    if (mounted) setState(() => _saving.remove(tab));
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final data = ref.watch(tabsProvider).value;
    final quiet = data?.quiet;
    if (data == null || quiet == null) return const SizedBox.shrink();
    return SettingsGroup(
      key: const Key('section.tabNotices'),
      title: l.noticeTabs,
      rows: [
        for (final t in tabOrder(data.tabs))
          SwitchListTile(
            key: Key('notice.tab.$t'),
            secondary: Icon(categoryIcon(t)),
            title: Text(tabName(l, t, data.tabs)),
            value: _saving[t] ?? !quiet.contains(t),
            onChanged: _saving.containsKey(t) ? null : (on) => _set(t, on),
          ),
        if (ref.watch(quietAccountsProvider).value case final q?)
          SettingsRow(
            key: const Key('notice.accounts'),
            icon: Icons.alternate_email,
            title: l.noticeAccounts,
            hint: switch ([
              for (final a in ref.watch(accountsProvider).value ?? const [])
                if (q.accounts.contains(a.id)) a.label,
              for (final a in q.addresses) a.address,
            ]) {
              [] => l.noticeAccountsAll,
              final off => l.noticeAccountsBut(off.join(', ')),
            },
            page: (_) => const QuietAccountsScreen(),
          ),
        SettingsRow(
          key: const Key('notice.rules'),
          icon: Icons.rule,
          title: l.noticeRules,
          hint: l.noticeRulesHint,
          page: (_) => const RulesScreen(),
        ),
      ],
    );
  }
}
