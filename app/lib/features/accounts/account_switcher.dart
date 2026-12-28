import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../core/haptics.dart';
import '../../core/motion/motion.dart';
import '../../core/widgets/sender_avatar.dart';
import '../../l10n/l10n.dart';
import '../mail/mail_view.dart';
import 'account_groups.dart';
import 'account_scope.dart';
import 'address_marks.dart';
import 'accounts_controller.dart';
import 'accounts_screen.dart';
import 'add_account_screen.dart';
import '../theme/theme_settings.dart';

/// The picture for a scope: the account's own picture, the group's colour
/// dots, or a stack icon for all accounts.
class ScopeAvatar extends ConsumerWidget {
  const ScopeAvatar({super.key, required this.scope, this.size = 32});
  final AccountScope scope;
  final double size;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final cs = Theme.of(context).colorScheme;
    final accounts = ref.watch(accountByIdProvider);
    Widget circle(Widget child, Color bg) => Container(
      width: size,
      height: size,
      decoration: BoxDecoration(color: bg, shape: BoxShape.circle),
      alignment: Alignment.center,
      child: child,
    );
    if (scope.accountId case final id?) {
      final a = accounts[id];
      final colors = ref.watch(addressColorsProvider);
      if (a != null && scope.address != null) {
        final color = colors.of(a, scope.address);
        return circle(
          Text(
            scope.address!.characters.first.toUpperCase(),
            style: TextStyle(
              fontSize: size * 0.45,
              fontWeight: FontWeight.w600,
              color:
                  ThemeData.estimateBrightnessForColor(color) == Brightness.dark
                  ? Colors.white
                  : Colors.black87,
            ),
          ),
          color,
        );
      }
      return SenderAvatar(
        address: a?.email ?? '',
        name: a?.label ?? '',
        size: size,
        badge: accounts.length > 1 && a != null ? colors.of(a) : null,
        badgeBorder: cs.surfaceContainerHigh,
      );
    }
    if (scope.groupId case final id?) {
      final g = ref.watch(accountGroupByIdProvider)[id];
      return circle(
        AccountGroupDots(
          colors: [
            for (final aid in g?.members ?? const <String>{})
              if (accounts[aid] case final a?)
                ref.watch(addressColorsProvider).of(a),
          ],
        ),
        cs.secondaryContainer,
      );
    }
    return circle(
      Icon(
        Icons.all_inbox_rounded,
        size: size * 0.55,
        color: cs.onPrimaryContainer,
      ),
      cs.primaryContainer,
    );
  }
}

/// The name a scope goes by.
String scopeName(
  AppLocalizations l,
  AccountScope scope,
  Map<String, Account> accounts,
  Map<String, AccountGroup> groups,
) {
  if (scope.address case final a?) return a;
  if (scope.accountId case final id?) return accounts[id]?.label ?? l.accounts;
  if (scope.groupId case final id?) return groups[id]?.name ?? l.accountGroups;
  return l.allAccounts;
}

/// The avatar at the end of the search bar. Tap to pick accounts; swipe
/// down or up on it to step to the next or previous one.
class AccountSwitcherButton extends ConsumerWidget {
  const AccountSwitcherButton({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final scope = ref.watch(accountScopeProvider);
    final counts = ref.watch(unreadCountsProvider).value;
    // New mail somewhere the current scope does not show.
    final elsewhere =
        counts != null &&
        !scope.isAll &&
        counts.accounts.entries.any(
          (e) =>
              e.value > 0 &&
              !(scopeAccountIds(
                    scope,
                    ref.watch(accountGroupByIdProvider),
                  )?.contains(e.key) ??
                  true),
        );
    void step(int by) {
      final before = ref.read(accountScopeProvider);
      final c = ref.read(accountScopeProvider.notifier);
      c.step(ref.read(scopeChoicesProvider), by: by);
      if (ref.read(accountScopeProvider) != before) Haptics.tick(ref);
    }

    return GestureDetector(
      onVerticalDragEnd: (d) {
        final v = d.primaryVelocity ?? 0;
        if (v.abs() > 200) step(v > 0 ? 1 : -1);
      },
      child: Tooltip(
        message: l.switchAccount,
        child: InkResponse(
          key: const Key('scope.button'),
          radius: 24,
          onTap: () {
            final box = context.findRenderObject() as RenderBox?;
            showAccountSwitcher(
              context,
              anchor: box == null
                  ? null
                  : box.localToGlobal(Offset.zero) & box.size,
            );
          },
          child: Padding(
            padding: const EdgeInsets.all(6),
            child: Badge(
              isLabelVisible: elsewhere,
              smallSize: 10,
              backgroundColor: cs.primary,
              child: AnimatedSwitcher(
                duration: reduceMotion(context)
                    ? Duration.zero
                    : Durations.medium2,
                switchInCurve: Curves.easeOutBack,
                transitionBuilder: (child, a) => FadeTransition(
                  opacity: a,
                  child: ScaleTransition(
                    scale: Tween(begin: 0.6, end: 1.0).animate(a),
                    child: child,
                  ),
                ),
                child: ScopeAvatar(
                  key: ValueKey(scope),
                  scope: scope,
                  size: 32,
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Opens the account picker: a card that drops from the top of the window
/// on phones, or from under the avatar ([anchor]) on wide screens.
Future<void> showAccountSwitcher(BuildContext context, {Rect? anchor}) {
  final l = context.l10n;
  return showGeneralDialog<void>(
    context: context,
    barrierDismissible: true,
    barrierLabel: l.close,
    barrierColor: Colors.black38,
    transitionDuration: reduceMotion(context)
        ? Duration.zero
        : Durations.medium2,
    pageBuilder: (context, _, _) {
      final size = MediaQuery.sizeOf(context);
      final wide = size.width >= 600;
      if (wide && anchor != null) {
        // Right edge under the avatar's, kept inside the window.
        final right = (size.width - anchor.right).clamp(12.0, size.width);
        return Stack(
          children: [
            Positioned(
              top: anchor.bottom + 8,
              right: right,
              bottom: 12,
              width: 400,
              child: const Align(
                alignment: Alignment.topCenter,
                child: AccountSwitcherSheet(),
              ),
            ),
          ],
        );
      }
      return SafeArea(
        child: Align(
          alignment: wide ? Alignment.topRight : Alignment.topCenter,
          child: Padding(
            padding: EdgeInsets.fromLTRB(12, wide ? 64 : 8, 12, 12),
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 420),
              child: const AccountSwitcherSheet(),
            ),
          ),
        ),
      );
    },
    transitionBuilder: (context, a, _, child) {
      final wide = MediaQuery.sizeOf(context).width >= 600;
      final curve = CurvedAnimation(
        parent: a,
        curve: Curves.easeOutCubic,
        reverseCurve: Curves.easeInCubic,
      );
      return FadeTransition(
        opacity: curve,
        child: ScaleTransition(
          alignment: wide ? Alignment.topRight : Alignment.topCenter,
          scale: Tween(begin: 0.9, end: 1.0).animate(curve),
          child: child,
        ),
      );
    },
  );
}

/// The picker's contents: all accounts, each account, each group, then
/// adding and managing accounts.
class AccountSwitcherSheet extends ConsumerWidget {
  const AccountSwitcherSheet({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final scope = ref.watch(accountScopeProvider);
    final accounts = ref.watch(accountsProvider).value ?? const <Account>[];
    final groups =
        ref.watch(accountGroupsProvider).value ?? const <AccountGroup>[];
    final byId = ref.watch(accountByIdProvider);
    final counts = ref.watch(unreadCountsProvider).value;

    void pick(AccountScope s) {
      ref.read(accountScopeProvider.notifier).select(s);
      Navigator.of(context).pop();
    }

    void push(Widget page) {
      final nav = Navigator.of(context);
      nav.pop();
      nav.push(MaterialPageRoute<void>(builder: (_) => page));
    }

    Widget row({
      required AccountScope s,
      required String title,
      String? subtitle,
      bool warn = false,
      bool small = false,
    }) {
      final n = counts?.of(s) ?? 0;
      final selected = s == scope;
      return _Row(
        key: Key('scope.${s.encode()}'),
        selected: selected,
        leading: ScopeAvatar(scope: s, size: small ? 28 : 36),
        small: small,
        title: title,
        subtitle: subtitle,
        warn: warn,
        trailing: n > 0
            ? Text(
                '$n',
                semanticsLabel: l.unreadCount(n),
                style: theme.textTheme.labelLarge?.copyWith(
                  color: selected ? cs.onSecondaryContainer : cs.primary,
                  fontWeight: FontWeight.w700,
                ),
              )
            : null,
        onTap: () => pick(s),
      );
    }

    return Material(
      color: cs.surfaceContainerHigh,
      borderRadius: Corners.of(context, 28),
      clipBehavior: Clip.antiAlias,
      elevation: 3,
      child: SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(8, 4, 8, 8),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                IconButton(
                  tooltip: l.close,
                  icon: const Icon(Icons.close),
                  onPressed: () => Navigator.of(context).pop(),
                ),
                Expanded(
                  child: Text(
                    'Mailmux',
                    textAlign: TextAlign.center,
                    style: theme.textTheme.titleMedium,
                  ),
                ),
                const SizedBox(width: 48),
              ],
            ),
            Material(
              color: cs.surfaceContainerLowest,
              borderRadius: Corners.of(context, 20),
              clipBehavior: Clip.antiAlias,
              child: Padding(
                padding: const EdgeInsets.all(4),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    row(
                      s: AccountScope.all,
                      title: l.allAccounts,
                      subtitle: l.accountCount(accounts.length),
                    ),
                    for (final a in accounts) ...[
                      row(
                        s: AccountScope.account(a.id),
                        title: a.label,
                        subtitle: a.status == AccountStatus.needsReauth
                            ? l.statusNeedsReauth
                            : a.label == a.email
                            ? null
                            : a.email,
                        warn: a.status == AccountStatus.needsReauth,
                      ),
                      if (a.aliases.isNotEmpty)
                        _Addresses(
                          key: Key('scope.addresses.${a.id}'),
                          count: a.aliases.length + 1,
                          open:
                              a.aliases.length < 6 ||
                              (scope.accountId == a.id &&
                                  scope.address != null),
                          children: [
                            for (final x in [
                              a.email.toLowerCase(),
                              ...a.aliases,
                            ])
                              row(
                                s: AccountScope.address(a.id, x),
                                title: x,
                                small: true,
                              ),
                          ],
                        ),
                    ],
                    if (groups.isNotEmpty) ...[
                      const Divider(indent: 16, endIndent: 16),
                      for (final g in groups)
                        row(
                          s: AccountScope.group(g.id),
                          title: g.name,
                          subtitle: groupMembers(g, byId),
                        ),
                    ],
                  ],
                ),
              ),
            ),
            const SizedBox(height: 4),
            if (accounts.length >= 2 ||
                accounts.any((a) => a.aliases.isNotEmpty))
              _Row(
                key: const Key('scope.newGroup'),
                leading: const _IconCircle(Icons.workspaces_outline),
                title: l.newGroup,
                onTap: () async {
                  final nav = Navigator.of(context);
                  final g = await showAccountGroupDialog(context);
                  if (g != null) {
                    ref
                        .read(accountScopeProvider.notifier)
                        .select(AccountScope.group(g.id));
                    if (nav.mounted) nav.pop();
                  }
                },
              ),
            _Row(
              key: const Key('scope.addAccount'),
              leading: const _IconCircle(Icons.person_add_alt_1_outlined),
              title: l.addAnotherAccount,
              onTap: () => push(const AddAccountScreen()),
            ),
            _Row(
              key: const Key('scope.manage'),
              leading: const _IconCircle(Icons.manage_accounts_outlined),
              title: l.manageAccounts,
              onTap: () => push(const AccountsScreen()),
            ),
          ],
        ),
      ),
    );
  }
}

class _IconCircle extends StatelessWidget {
  const _IconCircle(this.icon);
  final IconData icon;

  @override
  Widget build(BuildContext context) => SizedBox(
    width: 36,
    height: 36,
    child: Icon(icon, color: Theme.of(context).colorScheme.onSurfaceVariant),
  );
}

class _Row extends StatelessWidget {
  const _Row({
    super.key,
    required this.leading,
    required this.title,
    required this.onTap,
    this.subtitle,
    this.trailing,
    this.selected = false,
    this.warn = false,
    this.small = false,
  });

  /// One of the addresses under an account.
  final bool small;
  final Widget leading;
  final String title;
  final String? subtitle;
  final Widget? trailing;
  final bool selected;
  final bool warn;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final fg = selected ? cs.onSecondaryContainer : cs.onSurface;
    return Semantics(
      selected: selected,
      button: true,
      child: AnimatedContainer(
        duration: Durations.medium2,
        curve: Curves.easeOutCubic,
        decoration: BoxDecoration(
          color: selected ? cs.secondaryContainer : Colors.transparent,
          borderRadius: Corners.of(context, 16),
        ),
        child: InkWell(
          borderRadius: Corners.of(context, 16),
          onTap: onTap,
          child: Padding(
            padding: EdgeInsets.symmetric(
              horizontal: 12,
              vertical: small ? 8 : 10,
            ),
            child: Row(
              children: [
                leading,
                const SizedBox(width: 16),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style:
                            (small
                                    ? theme.textTheme.bodyMedium
                                    : theme.textTheme.bodyLarge)
                                ?.copyWith(
                                  color: fg,
                                  fontWeight: selected ? FontWeight.w600 : null,
                                ),
                      ),
                      if (subtitle case final s? when s.isNotEmpty)
                        Text(
                          s,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: theme.textTheme.bodySmall?.copyWith(
                            color: warn
                                ? cs.error
                                : selected
                                ? cs.onSecondaryContainer
                                : cs.onSurfaceVariant,
                          ),
                        ),
                    ],
                  ),
                ),
                if (trailing case final t?) ...[const SizedBox(width: 12), t],
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// The addresses of an account: at hand when they are few, else to unfold.
class _Addresses extends StatefulWidget {
  const _Addresses({
    super.key,
    required this.count,
    required this.open,
    required this.children,
  });
  final int count;
  final bool open;
  final List<Widget> children;

  @override
  State<_Addresses> createState() => _AddressesState();
}

class _AddressesState extends State<_Addresses> {
  late bool _open = widget.open;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsetsDirectional.only(start: 24),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (!widget.open)
          Align(
            alignment: AlignmentDirectional.centerStart,
            child: TextButton.icon(
              icon: Icon(_open ? Icons.expand_less : Icons.expand_more),
              label: Text(context.l10n.groupAddressCount(widget.count)),
              onPressed: () => setState(() => _open = !_open),
            ),
          ),
        if (_open) ...widget.children,
      ],
    ),
  );
}
