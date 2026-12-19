import '../../core/motion/motion.dart';
import '../compose/composer_windows.dart';
import '../compose/outbox.dart';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../l10n/l10n.dart';
import '../accounts/account_groups.dart';
import '../accounts/accounts_controller.dart';
import '../accounts/accounts_screen.dart';
import '../admin/admin_screen.dart';
import '../auth/session_controller.dart';
import '../compose/compose_screen.dart';
import '../live/live_banner.dart';
import '../mail/mail_controllers.dart';
import '../mail/mail_view.dart';
import '../mail/thread_list.dart';
import '../mail/thread_view.dart';
import '../settings/settings_screen.dart';
import 'layout_prefs.dart';
import 'mail_shortcuts.dart';

/// Window-size breakpoints (Material 3 window size classes).
const kExpandedWidth = 1200.0; // permanent drawer + list + reading pane
const kMediumWidth = 760.0; // rail + list + reading pane

IconData folderIcon(Folder f, {bool selected = false}) => switch (f) {
  Folder.inbox => selected ? Icons.inbox : Icons.inbox_outlined,
  Folder.sent => selected ? Icons.send : Icons.send_outlined,
  Folder.drafts => selected ? Icons.drafts : Icons.drafts_outlined,
  Folder.archive => selected ? Icons.archive : Icons.archive_outlined,
  Folder.spam => selected ? Icons.report : Icons.report_outlined,
  Folder.trash => selected ? Icons.delete : Icons.delete_outline,
};

String folderLabel(AppLocalizations l, Folder f) => switch (f) {
  Folder.inbox => l.folderUnifiedInbox,
  Folder.sent => l.folderSent,
  Folder.drafts => l.folderDrafts,
  Folder.archive => l.folderArchive,
  Folder.spam => l.folderSpam,
  Folder.trash => l.folderTrash,
};

String viewTitle(
  AppLocalizations l,
  MailView v,
  Map<String, Account> accounts, [
  Map<String, AccountGroup> groups = const {},
]) {
  if (v.isSearch) return l.searchResultsFor(v.query!);
  if (v.isMailbox) return v.mailboxName ?? '';
  if (v.groupId != null) return groups[v.groupId]?.name ?? l.accountGroups;
  if (v.accountId != null) return accounts[v.accountId]?.label ?? l.accounts;
  return folderLabel(l, v.folder!);
}

class HomeShell extends ConsumerWidget {
  const HomeShell({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final width = MediaQuery.sizeOf(context).width;
    final view = ref.watch(selectedViewProvider);
    final selectedThread = ref.watch(selectedThreadProvider);
    final twoPane = width >= kMediumWidth;
    final l = context.l10n;

    void openThread(ThreadSummary t) {
      if (twoPane) {
        ref.read(selectedThreadProvider.notifier).select(t.id);
      } else {
        Navigator.of(context).push(
          MaterialPageRoute<void>(
            builder: (_) => ThreadScreen(threadId: t.id, subject: t.subject),
          ),
        );
      }
    }

    final listPane = _ListPane(
      view: view,
      onOpen: openThread,
      selectedId: twoPane ? selectedThread : null,
    );

    final fab = HoverSpring(
      builder: (context, t) => FloatingActionButton.extended(
        key: const Key('fab.compose'),
        onPressed: () => openComposer(context),
        icon: MotionIcon(Icons.edit_outlined, t: t),
        label: Text(l.compose),
      ),
    );

    if (!twoPane) {
      return MailShortcuts(
        twoPane: false,
        child: Scaffold(
          drawer: const MailDrawer(modal: true),
          body: SafeArea(
            child: Column(
              children: [
                const LiveBanner(),
                Expanded(child: listPane),
              ],
            ),
          ),
          floatingActionButton: fab,
        ),
      );
    }

    final mode = ref.watch(readingPaneProvider);
    final sizes = ref.watch(paneSizesProvider);
    final cs = Theme.of(context).colorScheme;
    final expanded = width >= kExpandedWidth;
    final drawerOpen = expanded && !sizes.drawerCollapsed;
    void close() => ref.read(selectedThreadProvider.notifier).select(null);

    Widget pane(Widget child, {Key? key}) => Material(
      key: key,
      color: cs.surface,
      borderRadius: BorderRadius.circular(24),
      clipBehavior: Clip.antiAlias,
      child: child,
    );

    final reading = FadeThrough(
      child: selectedThread == null
          ? const _EmptyReadingPane(key: ValueKey('empty'))
          : ThreadView(
              key: ValueKey(selectedThread),
              threadId: selectedThread,
              onClose: close,
              closeIcon: mode == ReadingPane.none
                  ? Icons.arrow_back
                  : Icons.close,
            ),
    );

    final Widget panes = switch (mode) {
      ReadingPane.right => LayoutBuilder(
        builder: (context, box) {
          final w = clampListWidth(sizes.listWidth, box.maxWidth);
          return Row(
            children: [
              SizedBox(width: w, child: pane(listPane)),
              PaneHandle(
                axis: Axis.horizontal,
                onDrag: (d) => ref
                    .read(paneSizesProvider.notifier)
                    .preview(listWidth: clampListWidth(w + d, box.maxWidth)),
                onEnd: () => ref.read(paneSizesProvider.notifier).save(),
                onReset: () => ref.read(paneSizesProvider.notifier).reset(),
              ),
              Expanded(child: pane(reading)),
            ],
          );
        },
      ),
      ReadingPane.below => LayoutBuilder(
        builder: (context, box) {
          final share = sizes.listShare.clamp(0.2, 0.8);
          final h = (box.maxHeight - PaneHandle.thickness) * share;
          return Column(
            children: [
              SizedBox(height: h, child: pane(listPane)),
              PaneHandle(
                axis: Axis.vertical,
                onDrag: (d) => ref
                    .read(paneSizesProvider.notifier)
                    .preview(
                      listShare:
                          ((h + d) / (box.maxHeight - PaneHandle.thickness))
                              .clamp(0.2, 0.8),
                    ),
                onEnd: () => ref.read(paneSizesProvider.notifier).save(),
                onReset: () => ref.read(paneSizesProvider.notifier).reset(),
              ),
              Expanded(child: pane(reading)),
            ],
          );
        },
      ),
      // The list across the width; an open conversation takes its place.
      ReadingPane.none => FadeThrough(
        child: selectedThread == null
            ? pane(listPane, key: const ValueKey('list'))
            : pane(reading, key: ValueKey('read.$selectedThread')),
      ),
    };

    return ComposerWindows(
      child: MailShortcuts(
        twoPane: true,
        child: Scaffold(
          drawer: drawerOpen ? null : const MailDrawer(modal: true),
          backgroundColor: cs.surfaceContainer,
          body: SafeArea(
            child: Row(
              children: [
                AnimatedSwitcher(
                  duration: Durations.medium2,
                  switchInCurve: Easing.emphasizedDecelerate,
                  switchOutCurve: Easing.emphasizedAccelerate,
                  transitionBuilder: (child, a) => SizeTransition(
                    sizeFactor: a,
                    axis: Axis.horizontal,
                    alignment: AlignmentDirectional.centerStart,
                    child: FadeTransition(opacity: a, child: child),
                  ),
                  child: drawerOpen
                      ? const SizedBox(
                          key: ValueKey('drawer'),
                          width: 300,
                          child: MailDrawer(modal: false),
                        )
                      : _Rail(key: const ValueKey('rail'), canExpand: expanded),
                ),
                Expanded(
                  child: Column(
                    children: [
                      const LiveBanner(),
                      Expanded(
                        child: Padding(
                          padding: const EdgeInsets.fromLTRB(0, 8, 8, 8),
                          child: panes,
                        ),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// Keeps the list between 300 px and what leaves the reading pane 360 px.
double clampListWidth(double w, double total) {
  final max = total - PaneHandle.thickness - 360;
  return max < 300 ? 300 : w.clamp(300, max);
}

/// The gap between two panes, which can be dragged to resize them. A pill
/// grows in it on hover; a double click puts the default size back.
class PaneHandle extends StatefulWidget {
  const PaneHandle({
    super.key,
    required this.axis,
    required this.onDrag,
    required this.onEnd,
    required this.onReset,
  });

  static const thickness = 8.0;

  /// [Axis.horizontal]: panes side by side, the handle is dragged sideways.
  final Axis axis;
  final ValueChanged<double> onDrag;
  final VoidCallback onEnd;
  final VoidCallback onReset;

  @override
  State<PaneHandle> createState() => _PaneHandleState();
}

class _PaneHandleState extends State<PaneHandle> {
  var _hover = false;
  var _drag = false;

  @override
  Widget build(BuildContext context) {
    final side = widget.axis == Axis.horizontal;
    final cs = Theme.of(context).colorScheme;
    final active = _hover || _drag;
    return MouseRegion(
      cursor: side
          ? SystemMouseCursors.resizeColumn
          : SystemMouseCursors.resizeRow,
      onEnter: (_) => setState(() => _hover = true),
      onExit: (_) => setState(() => _hover = false),
      child: GestureDetector(
        key: const Key('pane.handle'),
        behavior: HitTestBehavior.opaque,
        onDoubleTap: widget.onReset,
        onHorizontalDragStart: side
            ? (_) => setState(() => _drag = true)
            : null,
        onHorizontalDragUpdate: side ? (d) => widget.onDrag(d.delta.dx) : null,
        onHorizontalDragEnd: side ? (_) => _end() : null,
        onVerticalDragStart: side ? null : (_) => setState(() => _drag = true),
        onVerticalDragUpdate: side ? null : (d) => widget.onDrag(d.delta.dy),
        onVerticalDragEnd: side ? null : (_) => _end(),
        child: SizedBox(
          width: side ? PaneHandle.thickness : null,
          height: side ? null : PaneHandle.thickness,
          child: Center(
            child: SpringBuilder(
              target: active ? 1 : 0,
              builder: (context, t, _) {
                final len = 24 + 24 * t;
                return Container(
                  width: side ? 4 : len,
                  height: side ? len : 4,
                  decoration: BoxDecoration(
                    color: (_drag ? cs.primary : cs.outline).withValues(
                      alpha: (0.25 + 0.75 * t).clamp(0, 1),
                    ),
                    borderRadius: BorderRadius.circular(2),
                  ),
                );
              },
            ),
          ),
        ),
      ),
    );
  }

  void _end() {
    setState(() => _drag = false);
    widget.onEnd();
  }
}

class _EmptyReadingPane extends StatelessWidget {
  const _EmptyReadingPane({super.key});

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    return Center(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(
            Icons.mark_email_read_outlined,
            size: 64,
            color: t.colorScheme.outlineVariant,
          ),
          const SizedBox(height: 12),
          Text(
            context.l10n.noThreadSelected,
            style: t.textTheme.bodyLarge?.copyWith(
              color: t.colorScheme.outline,
            ),
          ),
        ],
      ),
    );
  }
}

/// Search bar + thread list.
class _ListPane extends ConsumerStatefulWidget {
  const _ListPane({required this.view, required this.onOpen, this.selectedId});
  final MailView view;
  final void Function(ThreadSummary) onOpen;
  final String? selectedId;

  @override
  ConsumerState<_ListPane> createState() => _ListPaneState();
}

class _ListPaneState extends ConsumerState<_ListPane> {
  final _search = TextEditingController();
  MailView? _beforeSearch;

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  void _submit(String q) {
    final query = q.trim();
    if (query.isEmpty) return _clear();
    final current = ref.read(selectedViewProvider);
    if (!current.isSearch) _beforeSearch = current;
    ref.read(selectedViewProvider.notifier).select(MailView.search(query));
  }

  void _clear() {
    _search.clear();
    ref
        .read(selectedViewProvider.notifier)
        .select(_beforeSearch ?? MailView.unifiedInbox);
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final accounts = ref.watch(accountByIdProvider);
    // Two panes always show the drawer or a rail with its own menu button.
    final hasDrawerButton =
        (Scaffold.maybeOf(context)?.hasDrawer ?? false) &&
        MediaQuery.sizeOf(context).width < kMediumWidth;
    ref.listen(selectedViewProvider, (_, v) {
      if (!v.isSearch && _search.text.isNotEmpty) _search.clear();
    });
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(12, 12, 12, 4),
          child: SearchBar(
            key: const Key('search.bar'),
            controller: _search,
            focusNode: ref.watch(searchFocusProvider),
            hintText: l.searchHint,
            elevation: const WidgetStatePropertyAll(0),
            leading: hasDrawerButton
                ? IconButton(
                    tooltip: l.openNavigation,
                    icon: const Icon(Icons.menu),
                    onPressed: () => Scaffold.of(context).openDrawer(),
                  )
                : const Padding(
                    padding: EdgeInsets.only(left: 8),
                    child: Icon(Icons.search),
                  ),
            trailing: [
              if (widget.view.isSearch)
                IconButton(
                  tooltip: l.clearSearch,
                  icon: const Icon(Icons.close),
                  onPressed: _clear,
                ),
            ],
            onSubmitted: _submit,
            textInputAction: TextInputAction.search,
          ),
        ),
        Padding(
          padding: const EdgeInsets.fromLTRB(20, 8, 20, 4),
          child: Text(
            viewTitle(
              l,
              widget.view,
              accounts,
              ref.watch(accountGroupByIdProvider),
            ),
            key: const Key('list.title'),
            style: Theme.of(context).textTheme.titleMedium,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
        Expanded(
          child: FadeThrough(
            child: ThreadList(
              key: ValueKey(widget.view),
              view: widget.view,
              onOpen: widget.onOpen,
              selectedId: widget.selectedId,
            ),
          ),
        ),
      ],
    );
  }
}

/// Compact navigation for medium widths; accounts live in the modal drawer.
class _Rail extends ConsumerWidget {
  const _Rail({super.key, this.canExpand = false});

  /// Wide enough for the full drawer: the menu button unfolds it here
  /// instead of opening it over the content.
  final bool canExpand;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final view = ref.watch(selectedViewProvider);
    final idx = (view.accountId == null && view.folder != null)
        ? Folder.values.indexOf(view.folder!)
        : null;
    return NavigationRail(
      backgroundColor: Colors.transparent,
      labelType: NavigationRailLabelType.all,
      selectedIndex: idx,
      leading: Column(
        children: [
          Builder(
            builder: (ctx) => IconButton(
              key: const Key('rail.menu'),
              tooltip: l.openNavigation,
              icon: const Icon(Icons.menu),
              onPressed: canExpand
                  ? () => ref.read(paneSizesProvider.notifier).toggleDrawer()
                  : () => Scaffold.of(ctx).openDrawer(),
            ),
          ),
          const SizedBox(height: 8),
          HoverSpring(
            builder: (context, t) => FloatingActionButton(
              key: const Key('rail.compose'),
              elevation: 0,
              tooltip: l.compose,
              onPressed: () => openComposer(context),
              child: MotionIcon(Icons.edit_outlined, t: t),
            ),
          ),
          const SizedBox(height: 8),
        ],
      ),
      destinations: [
        for (final f in Folder.values)
          NavigationRailDestination(
            icon: Icon(folderIcon(f)),
            selectedIcon: Icon(folderIcon(f, selected: true)),
            label: Text(f == Folder.inbox ? l.folderInbox : folderLabel(l, f)),
          ),
      ],
      onDestinationSelected: (i) => ref
          .read(selectedViewProvider.notifier)
          .select(MailView.folder(Folder.values[i])),
    );
  }
}

/// Folders, per-account inboxes, then Accounts / Settings / Admin.
class MailDrawer extends ConsumerWidget {
  const MailDrawer({super.key, required this.modal});
  final bool modal;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final view = ref.watch(selectedViewProvider);
    final accounts = ref.watch(accountsProvider).value ?? const <Account>[];
    final user = ref.watch(currentUserProvider);

    final byAccount = {for (final a in accounts) a.id: a};
    final folders =
        [
          for (final m
              in ref.watch(mailboxesProvider).value ?? const <Mailbox>[])
            if (m.role == 'custom' &&
                m.selectable &&
                byAccount.containsKey(m.accountId))
              m,
        ]..sort((a, b) {
          final acc = accounts
              .indexWhere((x) => x.id == a.accountId)
              .compareTo(accounts.indexWhere((x) => x.id == b.accountId));
          return acc != 0
              ? acc
              : a.name.toLowerCase().compareTo(b.name.toLowerCase());
        });
    final groups =
        ref.watch(accountGroupsProvider).value ?? const <AccountGroup>[];
    final views = <MailView>[
      for (final f in Folder.values) MailView.folder(f),
      for (final g in groups) MailView.group(g.id),
      for (final a in accounts) MailView.folder(Folder.inbox, accountId: a.id),
      for (final m in folders)
        MailView.mailbox(m.id, m.name, accountId: m.accountId),
    ];
    final selectedIndex = views.indexOf(view);
    final extraBase = views.length;
    final outboxCount = ref.watch(outboxProvider).value?.length ?? 0;

    void push(Widget page) {
      if (modal) Navigator.of(context).pop();
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => page));
    }

    return NavigationDrawer(
      backgroundColor: modal ? null : Colors.transparent,
      selectedIndex: selectedIndex < 0 ? null : selectedIndex,
      onDestinationSelected: (i) {
        if (i < views.length) {
          ref.read(selectedViewProvider.notifier).select(views[i]);
          if (modal) Navigator.of(context).pop();
          return;
        }
        final extras = [
          if (outboxCount > 0) const OutboxScreen(),
          const AccountsScreen(),
          const SettingsScreen(),
          const AdminScreen(),
        ];
        push(extras[i - extraBase]);
      },
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(28, 20, 16, 12),
          child: Row(
            children: [
              Icon(
                Icons.all_inbox_rounded,
                color: Theme.of(context).colorScheme.primary,
              ),
              const SizedBox(width: 12),
              Expanded(
                child: Text(
                  'Mailmux',
                  style: Theme.of(context).textTheme.titleLarge,
                ),
              ),
              if (!modal)
                IconButton(
                  key: const Key('drawer.collapse'),
                  tooltip: l.collapseNavigation,
                  icon: const Icon(Icons.menu_open),
                  onPressed: () =>
                      ref.read(paneSizesProvider.notifier).toggleDrawer(),
                ),
            ],
          ),
        ),
        if (!modal)
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 4, 16, 12),
            child: Align(
              alignment: Alignment.centerLeft,
              child: HoverSpring(
                builder: (context, t) => FloatingActionButton.extended(
                  key: const Key('fab.compose'),
                  heroTag: null,
                  elevation: 1,
                  onPressed: () => openComposer(context),
                  icon: MotionIcon(Icons.edit_outlined, t: t),
                  label: Text(l.compose),
                ),
              ),
            ),
          ),
        for (final f in Folder.values)
          NavigationDrawerDestination(
            icon: Icon(folderIcon(f)),
            selectedIcon: Icon(folderIcon(f, selected: true)),
            label: Text(folderLabel(l, f)),
          ),
        if (groups.isNotEmpty) ...[
          const Padding(
            padding: EdgeInsets.symmetric(horizontal: 28),
            child: Divider(),
          ),
          Padding(
            padding: const EdgeInsets.fromLTRB(28, 12, 16, 8),
            child: Text(
              l.accountGroups,
              style: Theme.of(context).textTheme.titleSmall,
            ),
          ),
          for (final g in groups)
            NavigationDrawerDestination(
              key: Key('drawer.group.${g.id}'),
              icon: AccountGroupDots(
                colors: [
                  for (final id in g.accountIds)
                    if (byAccount[id] case final a?) Color(a.colorValue),
                ],
              ),
              label: Flexible(
                child: Text(g.name, overflow: TextOverflow.ellipsis),
              ),
            ),
        ],
        if (accounts.isNotEmpty) ...[
          const Padding(
            padding: EdgeInsets.symmetric(horizontal: 28),
            child: Divider(),
          ),
          Padding(
            padding: EdgeInsets.fromLTRB(
              28,
              accounts.length >= 2 ? 0 : 12,
              16,
              accounts.length >= 2 ? 0 : 8,
            ),
            child: Row(
              children: [
                Expanded(
                  child: Text(
                    l.accounts,
                    style: Theme.of(context).textTheme.titleSmall,
                  ),
                ),
                if (accounts.length >= 2)
                  MotionIconButton(
                    key: const Key('drawer.newGroup'),
                    icon: Icons.add,
                    tooltip: l.newGroup,
                    onPressed: () async {
                      final g = await showAccountGroupDialog(context);
                      if (g != null) {
                        ref
                            .read(selectedViewProvider.notifier)
                            .select(MailView.group(g.id));
                        if (modal && context.mounted) {
                          Navigator.of(context).maybePop();
                        }
                      }
                    },
                  ),
              ],
            ),
          ),
          for (final a in accounts)
            NavigationDrawerDestination(
              icon: Badge(
                isLabelVisible: a.status == AccountStatus.needsReauth,
                smallSize: 8,
                child: Icon(Icons.circle, size: 14, color: Color(a.colorValue)),
              ),
              label: Flexible(
                child: Text(a.label, overflow: TextOverflow.ellipsis),
              ),
            ),
        ],
        if (folders.isNotEmpty) ...[
          const Padding(
            padding: EdgeInsets.symmetric(horizontal: 28),
            child: Divider(),
          ),
          Padding(
            padding: const EdgeInsets.fromLTRB(28, 12, 16, 8),
            child: Text(
              l.foldersAndLabels,
              style: Theme.of(context).textTheme.titleSmall,
            ),
          ),
          for (final m in folders)
            NavigationDrawerDestination(
              key: Key('drawer.mailbox.${m.id}'),
              icon: Icon(
                Icons.label_outline,
                color: accounts.length > 1
                    ? Color(byAccount[m.accountId]!.colorValue)
                    : null,
              ),
              selectedIcon: const Icon(Icons.label),
              label: Flexible(
                child: Text(m.name, overflow: TextOverflow.ellipsis),
              ),
            ),
        ],
        const Padding(
          padding: EdgeInsets.symmetric(horizontal: 28, vertical: 4),
          child: Divider(),
        ),
        if (outboxCount > 0)
          NavigationDrawerDestination(
            key: const Key('drawer.outbox'),
            icon: Badge.count(
              count: outboxCount,
              child: const Icon(Icons.outbox_outlined),
            ),
            label: Text(l.outbox),
          ),
        NavigationDrawerDestination(
          icon: const Icon(Icons.manage_accounts_outlined),
          label: Text(l.manageAccounts),
        ),
        NavigationDrawerDestination(
          icon: const Icon(Icons.settings_outlined),
          label: Text(l.settings),
        ),
        if (user?.isAdmin ?? false)
          NavigationDrawerDestination(
            icon: const Icon(Icons.admin_panel_settings_outlined),
            label: Text(l.admin),
          ),
      ],
    );
  }
}
