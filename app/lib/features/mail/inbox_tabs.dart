import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/haptics.dart';
import '../../core/prefs/ui_prefs.dart';
import '../../l10n/l10n.dart';
import '../accounts/account_scope.dart';
import 'mail_controllers.dart';
import 'mail_view.dart';
import '../theme/theme_settings.dart';

/// Inbox tabs, in the order shown.
const inboxCategories = [
  'primary',
  'promotions',
  'social',
  'updates',
  'forums',
];

final inboxTabsProvider = NotifierProvider<InboxTabsController, bool>(
  InboxTabsController.new,
);

/// Whether the inbox is split into tabs, synced (`inbox.tabs`, default on).
class InboxTabsController extends Notifier<bool> {
  static const _path = ['inbox', 'tabs'];

  @override
  bool build() =>
      ref.watch(uiPrefsProvider.select((p) => p.at(_path))) != false;

  Future<void> set(bool on) async {
    state = on;
    await ref.read(uiPrefsProvider.notifier).set(_path, on);
  }
}

String categoryLabel(AppLocalizations l, String c) => switch (c) {
  'promotions' => l.categoryPromotions,
  'social' => l.categorySocial,
  'updates' => l.categoryUpdates,
  'forums' => l.categoryForums,
  _ => l.categoryPrimary,
};

IconData categoryIcon(String c) => switch (c) {
  'promotions' => Icons.sell_outlined,
  'social' => Icons.people_outline,
  'updates' => Icons.info_outline,
  'forums' => Icons.forum_outlined,
  _ => Icons.inbox_outlined,
};

/// The tab strip above an inbox. Unread counts are shown on the tabs other
/// than Primary while all accounts are shown (the counts cover them all).
/// Where there is no room for every name, only the selected tab keeps its.
class InboxTabs extends ConsumerWidget {
  const InboxTabs({super.key, required this.view});

  final MailView view;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final color = Theme.of(context).colorScheme.primary;
    final current = view.category ?? 'primary';
    final counts = view.isUnscoped
        ? ref.watch(unreadCountsProvider).value?.categories
        : null;
    return SizedBox(
      height: 48,
      child: LayoutBuilder(
        builder: (context, box) => ListView(
          key: const Key('inbox.tabs'),
          scrollDirection: Axis.horizontal,
          padding: const EdgeInsets.symmetric(horizontal: 8),
          children: [
            for (final c in inboxCategories)
              _Tab(
                key: Key('inbox.tab.$c'),
                icon: categoryIcon(c),
                name: categoryLabel(l, c),
                showName: box.maxWidth >= 640 || c == current,
                count: c == 'primary' ? 0 : counts?[c] ?? 0,
                selected: c == current,
                color: color,
                onTap: () {
                  if (c == current) return;
                  Haptics.tick(ref);
                  ref
                      .read(selectedViewProvider.notifier)
                      .select(view.withCategory(c == 'primary' ? null : c));
                },
              ),
          ],
        ),
      ),
    );
  }
}

class _Tab extends StatelessWidget {
  const _Tab({
    super.key,
    required this.icon,
    required this.name,
    required this.showName,
    required this.count,
    required this.selected,
    required this.onTap,
    required this.color,
  });

  final IconData icon;
  final String name;
  final bool showName;
  final int count;
  final bool selected;
  final VoidCallback onTap;
  final Color color;

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    final fg = selected ? color : t.colorScheme.onSurfaceVariant;
    final tab = InkWell(
      onTap: onTap,
      borderRadius: Corners.of(context, 12),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 12),
        decoration: BoxDecoration(
          border: Border(
            bottom: BorderSide(
              color: selected ? color : Colors.transparent,
              width: 3,
            ),
          ),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(icon, size: 20, color: fg),
            if (showName) ...[
              const SizedBox(width: 8),
              Text(
                name,
                style: t.textTheme.titleSmall?.copyWith(
                  color: fg,
                  fontWeight: selected ? FontWeight.w700 : FontWeight.w500,
                ),
              ),
            ],
            if (count > 0) ...[
              const SizedBox(width: 6),
              Badge.count(
                count: count,
                backgroundColor: color,
                textColor: t.colorScheme.onPrimary,
              ),
            ],
          ],
        ),
      ),
    );
    return Semantics(
      selected: selected,
      button: true,
      label: showName ? null : name,
      child: showName ? tab : Tooltip(message: name, child: tab),
    );
  }
}
