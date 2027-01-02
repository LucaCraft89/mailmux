import 'dart:async';

import '../../core/brand.dart';
import '../../core/desktop/desktop_app.dart';
import '../../core/home_widget/home_widget.dart';
import '../../core/push/device_push.dart';
import '../../core/push/mail_notices.dart';
import '../theme/theme_controller.dart' show sharedPreferencesProvider;
import '../../core/motion/motion.dart';
import '../compose/composer_windows.dart';
import '../compose/outside_host.dart';
import '../compose/outbox.dart';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../l10n/l10n.dart';
import '../accounts/account_scope.dart';
import '../accounts/address_marks.dart';
import '../accounts/account_switcher.dart';
import '../accounts/accounts_controller.dart';
import '../accounts/accounts_screen.dart';
import '../accounts/import_line.dart';
import '../admin/admin_screen.dart';
import '../auth/session_controller.dart';
import '../compose/compose_screen.dart';
import '../ai/ai.dart';
import '../ai/ask.dart';
import '../ai/chat.dart';
import '../ai/digest.dart';
import '../live/live_banner.dart';
import '../live/live_events.dart';
import '../mail/approvals.dart';
import '../mail/follow_ups.dart';
import '../mail/mail_actions.dart';
import '../mail/mail_controllers.dart';
import '../mail/mail_drag.dart';
import '../mail/mail_view.dart';
import '../mail/offline_download.dart';
import '../mail/smart_folders.dart';
import '../mail/thread_actions.dart';
import '../mail/thread_list.dart';
import '../mail/thread_view.dart';
import '../settings/push_settings.dart';
import '../settings/quiet_hours.dart';
import '../settings/app_update.dart';
import '../settings/settings_screen.dart';
import 'layout_prefs.dart';
import 'mail_shortcuts.dart';
import 'search_suggestions.dart';
import '../accounts/reconnect.dart';
import '../mail/inbox_tabs.dart';
import '../mail/files_screen.dart';
import '../mail/labels.dart';
import '../mail/look_for_mail.dart';
import '../theme/own_files.dart';
import '../theme/theme_settings.dart';

/// Window-size breakpoints (Material 3 window size classes).
const kExpandedWidth = 1200.0; // permanent drawer + list + reading pane
const kMediumWidth = 760.0; // rail + list + reading pane

IconData folderIcon(Folder f, {bool selected = false}) => switch (f) {
  Folder.inbox => selected ? Icons.inbox : Icons.inbox_outlined,
  Folder.starred => selected ? Icons.star : Icons.star_border,
  Folder.snoozed => selected ? Icons.watch_later : Icons.watch_later_outlined,
  Folder.sent => selected ? Icons.send : Icons.send_outlined,
  Folder.drafts => selected ? Icons.drafts : Icons.drafts_outlined,
  Folder.archive => selected ? Icons.archive : Icons.archive_outlined,
  Folder.spam => selected ? Icons.report : Icons.report_outlined,
  Folder.trash => selected ? Icons.delete : Icons.delete_outline,
};

String folderLabel(AppLocalizations l, Folder f) => switch (f) {
  Folder.inbox => l.folderUnifiedInbox,
  Folder.starred => l.folderStarred,
  Folder.snoozed => l.folderSnoozed,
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
  if (v.isLabel) return v.labelName ?? '';
  if (v.folder == Folder.inbox && !v.isUnscoped) return l.folderInbox;
  return folderLabel(l, v.folder!);
}

class HomeShell extends ConsumerWidget {
  const HomeShell({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final width = MediaQuery.sizeOf(context).width;
    ref.watch(offlineDownloadProvider);
    ref.watch(quietHoursProvider); // follows this device's clock
    ref.watch(pushFollowsUserProvider);
    final view = ref.watch(selectedViewProvider);
    final selectedThread = ref.watch(selectedThreadProvider);
    final twoPane = width >= kMediumWidth;
    final l = context.l10n;

    void openById(String id, String subject) {
      if (twoPane) {
        ref.read(selectedThreadProvider.notifier).select(id);
      } else {
        Navigator.of(context).push(
          MaterialPageRoute<void>(
            builder: (_) => ThreadScreen(threadId: id, subject: subject),
          ),
        );
      }
    }

    ref.listen(unreadCountsProvider, (_, now) {
      if (!now.hasValue) return;
      final api = ref.read(apiProvider);
      unawaited(tidyMailNotices(api));
      ref
          .read(homeWidgetProvider)
          ?.refresh(api, tabs: ref.read(inboxTabsProvider))
          .ignore();
      if (ref.read(desktopAppProvider) case final desktop?) {
        MailNotices(api, desktop.mail(api), ref.read(sharedPreferencesProvider))
            .tidy()
            // Offline: the next change tries again.
            .ignore();
      }
    });

    void openThread(ThreadSummary t) => openById(t.id, t.subject);

    final listPane = _ListPane(
      view: view,
      onOpen: openThread,
      wide: twoPane,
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
      return OutsideRequestHost(
        child: MailShortcuts(
          twoPane: false,
          child: BackdropArea(
            base: Theme.of(context).colorScheme.surface,
            builder: (_, pane) => Scaffold(
              backgroundColor: pane,
              drawer: const MailDrawer(modal: true),
              body: SafeArea(
                child: Column(
                  children: [
                    const LiveBanner(),
                    const ReauthBanner(),
                    const UnsentBanner(),
                    const ApprovalBanner(),
                    FollowUpBanner(onOpen: openById),
                    const DigestBanner(),
                    Expanded(child: listPane),
                  ],
                ),
              ),
              floatingActionButton: fab,
            ),
          ),
        ),
      );
    }

    final chosen = ref.watch(readingPaneProvider);
    // A phone held sideways has no height to share.
    final mode =
        chosen == ReadingPane.below && MediaQuery.sizeOf(context).height < 500
        ? ReadingPane.right
        : chosen;
    final sizes = ref.watch(paneSizesProvider);
    final cs = Theme.of(context).colorScheme;
    final expanded = width >= kExpandedWidth;
    final drawerOpen = expanded && !sizes.drawerCollapsed;
    void close() => ref.read(selectedThreadProvider.notifier).select(null);

    // Messages bring their own colours, so nothing shows through them.
    Widget pane(Widget child, {Key? key, required Color color}) => Material(
      key: key,
      color: color,
      borderRadius: Corners.of(context, 24),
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

    Widget panes(Color see) {
      final readingColor = selectedThread == null ? see : cs.surface;
      return switch (mode) {
        ReadingPane.right => LayoutBuilder(
          builder: (context, box) {
            final w = clampListWidth(sizes.listWidth, box.maxWidth);
            return Row(
              children: [
                SizedBox(
                  width: w,
                  child: pane(listPane, color: see),
                ),
                PaneHandle(
                  axis: Axis.horizontal,
                  onDrag: (d) => ref
                      .read(paneSizesProvider.notifier)
                      .preview(listWidth: clampListWidth(w + d, box.maxWidth)),
                  onEnd: () => ref.read(paneSizesProvider.notifier).save(),
                  onReset: () => ref.read(paneSizesProvider.notifier).reset(),
                ),
                Expanded(child: pane(reading, color: readingColor)),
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
                SizedBox(
                  height: h,
                  child: pane(listPane, color: see),
                ),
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
                Expanded(child: pane(reading, color: readingColor)),
              ],
            );
          },
        ),
        // The list across the width; an open conversation takes its place.
        ReadingPane.none => FadeThrough(
          child: selectedThread == null
              ? pane(listPane, key: const ValueKey('list'), color: see)
              : pane(
                  reading,
                  key: ValueKey('read.$selectedThread'),
                  color: cs.surface,
                ),
        ),
      };
    }

    return ComposerWindows(
      child: OutsideRequestHost(
        child: MailShortcuts(
          twoPane: true,
          child: BackdropArea(
            base: cs.surfaceContainer,
            builder: (_, see) => Scaffold(
              drawer: drawerOpen ? null : const MailDrawer(modal: true),
              backgroundColor: Colors.transparent,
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
                          : _Rail(
                              key: const ValueKey('rail'),
                              canExpand: expanded,
                            ),
                    ),
                    Expanded(
                      child: Column(
                        children: [
                          const LiveBanner(),
                          const ReauthBanner(),
                          const UnsentBanner(),
                          const ApprovalBanner(),
                          FollowUpBanner(onOpen: openById),
                          const DigestBanner(),
                          Expanded(
                            child: Padding(
                              padding: const EdgeInsets.fromLTRB(0, 8, 8, 8),
                              child: panes(see),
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
              color: t.colorScheme.onSurfaceVariant,
            ),
          ),
        ],
      ),
    );
  }
}

/// Search bar + thread list.
class _ListPane extends ConsumerStatefulWidget {
  const _ListPane({
    required this.view,
    required this.onOpen,
    required this.wide,
    this.selectedId,
  });
  final MailView view;
  final bool wide;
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
    ref.read(recentSearchesProvider.notifier).add(query);
    ref.read(selectedViewProvider.notifier).search(query);
  }

  void _clear() {
    _search.clear();
    final back = _beforeSearch;
    final views = ref.read(selectedViewProvider.notifier);
    if (back == null) {
      views.selectFolder(Folder.inbox);
    } else {
      // The account may have changed while searching.
      views.select(
        back.isMailbox ? back : back.withScope(ref.read(accountScopeProvider)),
      );
    }
  }

  /// Whether the system's back button leaves the app from here.
  bool get _atHome {
    final v = widget.view;
    return !ref.read(searchFocusProvider).hasFocus &&
        ref.read(threadSelectionProvider).isEmpty &&
        widget.selectedId == null &&
        !v.isSearch &&
        v.folder == Folder.inbox;
  }

  /// One step back towards the inbox.
  void _back() {
    final focus = ref.read(searchFocusProvider);
    final scaffold = Scaffold.maybeOf(context);
    if (scaffold?.isDrawerOpen ?? false) return scaffold!.closeDrawer();
    if (focus.hasFocus) return focus.unfocus();
    if (ref.read(threadSelectionProvider).isNotEmpty) {
      return ref.read(threadSelectionProvider.notifier).clear();
    }
    if (widget.selectedId != null) {
      return ref.read(selectedThreadProvider.notifier).select(null);
    }
    if (widget.view.isSearch) return _clear();
    ref.read(selectedViewProvider.notifier).selectFolder(Folder.inbox);
  }

  @override
  Widget build(BuildContext context) {
    ref.watch(threadSelectionProvider.select((s) => s.isEmpty));
    final focus = ref.watch(searchFocusProvider);
    final pane = _pane(context);
    return ListenableBuilder(
      listenable: focus,
      builder: (context, _) => PopScope(
        canPop: _atHome,
        onPopInvokedWithResult: (popped, _) {
          if (!popped) _back();
        },
        child: pane,
      ),
    );
  }

  Widget _pane(BuildContext context) {
    final l = context.l10n;
    final accounts = ref.watch(accountByIdProvider);
    // Two panes always show the drawer or a rail with its own menu button.
    final hasDrawerButton =
        (Scaffold.maybeOf(context)?.hasDrawer ?? false) &&
        MediaQuery.sizeOf(context).width < kMediumWidth;
    ref.listen(selectedViewProvider, (prev, v) {
      if (!v.isSearch && _search.text.isNotEmpty) _search.clear();
      // A smart folder: show its search, and let ✕ go back from it.
      if (v.isSearch && _search.text.trim() != v.query) _search.text = v.query!;
      if (v.isSearch && prev != null && !prev.isSearch) _beforeSearch = prev;
    });
    final smart = smartFolderFor(
      ref.watch(smartFoldersProvider),
      widget.view.query,
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(12, 12, 12, 4),
          child: SearchSuggestions(
            controller: _search,
            focus: ref.watch(searchFocusProvider),
            onSearch: _submit,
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
                const AccountSwitcherButton(),
              ],
              onSubmitted: _submit,
              // On phones the field would keep the focus.
              onTapOutside: (_) => ref.read(searchFocusProvider).unfocus(),
              textInputAction: TextInputAction.search,
            ),
          ),
        ),
        Padding(
          padding: const EdgeInsets.fromLTRB(20, 8, 20, 4),
          child: Row(
            children: [
              Expanded(
                child: Text(
                  smart?.name ??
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
              if (widget.view.query case final query?)
                TextButton.icon(
                  key: const Key('search.save'),
                  icon: Icon(
                    smart == null
                        ? Icons.bookmark_add_outlined
                        : Icons.edit_outlined,
                    size: 18,
                  ),
                  label: Text(smart == null ? l.smartFolderSave : l.edit),
                  onPressed: () => editSmartFolder(
                    context,
                    ref,
                    query: query,
                    folder: smart,
                  ),
                )
              else ...[
                _ListButtons(view: widget.view),
                // A phone pulls the list down.
                if (widget.wide) _LookButton(view: widget.view),
              ],
            ],
          ),
        ),
        AnimatedSize(
          duration: Durations.medium2,
          curve: Curves.easeOutCubic,
          alignment: Alignment.topCenter,
          child: ImportLine(view: widget.view),
        ),
        AnimatedSize(
          duration: Durations.medium2,
          curve: Curves.easeOutCubic,
          alignment: Alignment.topCenter,
          child: !widget.view.isSearch
              ? const SizedBox(width: double.infinity)
              : _SearchOptions(view: widget.view),
        ),
        if (widget.view.folder == Folder.inbox &&
            !widget.view.isSearch &&
            ref.watch(inboxTabsProvider))
          InboxTabs(view: widget.view),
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

/// The order, only what is unread, and nothing unread any more.
class _ListButtons extends ConsumerWidget {
  const _ListButtons({required this.view});
  final MailView view;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final some = ref.watch(
      threadListProvider(view).select((s) => s.items.any((t) => t.unread)),
    );
    ButtonStyle? chosen(bool on) => on
        ? IconButton.styleFrom(
            backgroundColor: Theme.of(context).colorScheme.secondaryContainer,
          )
        : null;
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        if (some)
          IconButton(
            key: const Key('list.markAllRead'),
            visualDensity: VisualDensity.compact,
            tooltip: l.markAllRead,
            onPressed: () => markAllRead(context, ref, view),
            icon: const Icon(Icons.done_all, size: 20),
          ),
        IconButton(
          key: const Key('list.oldest'),
          visualDensity: VisualDensity.compact,
          tooltip: l.oldestFirst,
          isSelected: view.oldest,
          style: chosen(view.oldest),
          onPressed: () => ref
              .read(selectedViewProvider.notifier)
              .select(view.withOldest(!view.oldest)),
          icon: const Icon(Icons.swap_vert, size: 20),
        ),
        IconButton(
          key: const Key('list.unread'),
          visualDensity: VisualDensity.compact,
          tooltip: l.unreadOnly,
          isSelected: view.unread,
          style: chosen(view.unread),
          onPressed: () => ref
              .read(selectedViewProvider.notifier)
              .select(view.withUnread(!view.unread)),
          icon: const Icon(Icons.filter_list, size: 20),
        ),
      ],
    );
  }
}

class _LookButton extends ConsumerWidget {
  const _LookButton({required this.view});
  final MailView view;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final looking = ref.watch(lookingForMailProvider);
    return IconButton(
      key: const Key('list.look'),
      visualDensity: VisualDensity.compact,
      tooltip: context.l10n.lookForMail,
      onPressed: looking ? null : () => lookForMail(context, ref, view),
      icon: looking
          ? const SizedBox.square(dimension: 20, child: LoadingIndicator())
          : const Icon(Icons.refresh, size: 20),
    );
  }
}

/// Below a search: where it looked, and by what.
class _SearchOptions extends ConsumerWidget {
  const _SearchOptions({required this.view});
  final MailView view;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final small = Theme.of(context).textTheme.bodySmall;
    final views = ref.read(selectedViewProvider.notifier);
    final (can, pending, begins) = ref.watch(
      threadListProvider(view)
          .select((s) => (s.canSearchMeaning, s.pending, s.begins)),
    );
    final scoped = !view.isUnscoped;
    final meaning = can || view.byMeaning;
    final hasAi = ref.watch(aiProvider) != null;
    if (!scoped && !meaning && !hasAi && !begins) {
      return const SizedBox(width: double.infinity);
    }
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 0, 16, 4),
      child: Wrap(
        spacing: 8,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          if (hasAi)
            ActionChip(
              key: const Key('search.ask'),
              avatar: const Icon(Icons.auto_awesome_outlined, size: 18),
              label: Text(l.askTitle),
              onPressed: () => Navigator.of(context).push(
                MaterialPageRoute<void>(
                  builder: (_) => AskScreen(question: view.query!),
                ),
              ),
            ),
          if (meaning)
            Tooltip(
              message: l.searchByMeaningHint,
              child: FilterChip(
                key: const Key('search.meaning'),
                avatar: const Icon(Icons.lightbulb_outline_rounded, size: 18),
                showCheckmark: false,
                label: Text(l.searchByMeaning),
                selected: view.byMeaning,
                onSelected: (v) => views.search(
                  view.query!,
                  everywhere: view.isUnscoped,
                  byMeaning: v,
                ),
              ),
            ),
          if (scoped) ...[
            Text(
              l.searchScoped(
                scopeName(
                  l,
                  ref.watch(accountScopeProvider),
                  ref.watch(accountByIdProvider),
                  ref.watch(accountGroupByIdProvider),
                ),
              ),
              style: small,
            ),
            ActionChip(
              key: const Key('search.everywhere'),
              avatar: const Icon(Icons.all_inbox_rounded, size: 18),
              label: Text(l.searchEverywhere),
              onPressed: () => views.search(view.query!, everywhere: true),
            ),
          ],
          if (pending > 0) Text(l.searchMeaningPending(pending), style: small),
          if (begins)
            Text(l.searchBegins, key: const Key('search.begins'), style: small),
        ],
      ),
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
    final nav = ref.watch(navPrefsProvider);
    final railFolders = [
      for (final f in nav.folders)
        if (!nav.folderHidden(f)) f,
    ];
    final i = view.folder != null ? railFolders.indexOf(view.folder!) : -1;
    final idx = i < 0 ? null : i;
    return RailDropArea(
      folders: railFolders,
      builder: (icon) => NavigationRail(
        backgroundColor: Colors.transparent,
        // A phone held sideways is not high enough for all folders.
        scrollable: true,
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
          for (final f in railFolders)
            NavigationRailDestination(
              icon: icon(f, Icon(folderIcon(f))),
              selectedIcon: icon(f, Icon(folderIcon(f, selected: true))),
              label: Text(
                f == Folder.inbox ? l.folderInbox : folderLabel(l, f),
              ),
            ),
        ],
        onDestinationSelected: (i) => ref
            .read(selectedViewProvider.notifier)
            .selectFolder(railFolders[i]),
      ),
    );
  }
}

/// The drawer's "More" section (hidden folders and labels) is open.
final drawerMoreOpenProvider = NotifierProvider<_Toggle, bool>(_Toggle.new);

class _Toggle extends Notifier<bool> {
  @override
  bool build() => false;
  void toggle() => state = !state;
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
    final scope = ref.watch(accountScopeProvider);
    final inScope = scopeAccountIds(scope, ref.watch(accountGroupByIdProvider));
    final folders =
        [
          for (final m
              in ref.watch(mailboxesProvider).value ?? const <Mailbox>[])
            if (m.role == 'custom' &&
                m.selectable &&
                byAccount.containsKey(m.accountId) &&
                (inScope?.contains(m.accountId) ?? true))
              m,
        ]..sort((a, b) {
          final acc = accounts
              .indexWhere((x) => x.id == a.accountId)
              .compareTo(accounts.indexWhere((x) => x.id == b.accountId));
          return acc != 0
              ? acc
              : a.name.toLowerCase().compareTo(b.name.toLowerCase());
        });
    final nav = ref.watch(navPrefsProvider);
    final labels = nav.orderLabels(folders);
    MailView folderView(Folder f) => MailView.folder(
      f,
      accountId: scope.accountId,
      address: scope.address,
      groupId: scope.groupId,
    );
    MailView labelView(Mailbox m) =>
        MailView.mailbox(m.id, m.name, accountId: m.accountId);
    final shownFolders = [
      for (final f in nav.folders)
        if (!nav.folderHidden(f)) f,
    ];
    final shownLabels = [
      for (final m in labels)
        if (!nav.labelHidden(m.id)) m,
    ];
    final hiddenFolders = [
      for (final f in nav.folders)
        if (nav.folderHidden(f)) f,
    ];
    final hiddenLabels = [
      for (final m in labels)
        if (nav.labelHidden(m.id)) m,
    ];
    final anyHidden = hiddenFolders.isNotEmpty || hiddenLabels.isNotEmpty;
    // Any inbox tab selects the Inbox entry.
    final all = view.withUnread(false);
    final at = all.category == null ? all : all.withCategory(null);
    // Hidden entries open under "More"; one that is selected keeps it open.
    final moreOpen =
        anyHidden &&
        (ref.watch(drawerMoreOpenProvider) ||
            hiddenFolders.map(folderView).contains(at) ||
            hiddenLabels.map(labelView).contains(at));
    final ownLabels = ref.watch(labelsProvider).value ?? const <MailLabel>[];
    final labelUnread =
        ref.watch(unreadCountsProvider).value?.labels ?? const <String, int>{};
    MailView ownLabelView(MailLabel x) => MailView.label(
      x.id,
      x.name,
      accountId: scope.accountId,
      address: scope.address,
      groupId: scope.groupId,
    );
    final smart = ref.watch(smartFoldersProvider);
    final views = <MailView>[
      ...shownFolders.map(folderView),
      ...shownLabels.map(labelView),
      if (moreOpen) ...[
        ...hiddenFolders.map(folderView),
        ...hiddenLabels.map(labelView),
      ],
      ...ownLabels.map(ownLabelView),
      for (final f in smart)
        MailView.search(
          f.query,
          accountId: scope.accountId,
          address: scope.address,
          groupId: scope.groupId,
        ),
    ];
    final selectedIndex = views.indexOf(at);
    final extraBase = views.length;
    final outboxCount = ref.watch(outboxProvider).value?.length ?? 0;

    NavigationDrawerDestination folderDest(Folder f) => DropDestination(
      on: FolderDrop(f),
      key: Key('drawer.folder.${f.name}'),
      icon: Icon(folderIcon(f)),
      selectedIcon: Icon(folderIcon(f, selected: true)),
      label: Text(
        f == Folder.inbox && !scope.isAll ? l.folderInbox : folderLabel(l, f),
      ),
    );
    NavigationDrawerDestination labelDest(Mailbox m) => DropDestination(
      on: MailboxDrop(m),
      key: Key('drawer.mailbox.${m.id}'),
      icon: Icon(
        Icons.label_outline,
        color: accounts.length > 1 && (inScope?.length ?? 2) > 1
            ? ref.watch(addressColorsProvider).of(byAccount[m.accountId]!)
            : null,
      ),
      selectedIcon: const Icon(Icons.label),
      label: Flexible(child: Text(m.name, overflow: TextOverflow.ellipsis)),
    );

    NavigationDrawerDestination ownLabelDest(MailLabel x) {
      final n = labelUnread[x.id] ?? 0;
      final c = labelColor(Theme.of(context).colorScheme, x.color);
      return DropDestination(
        on: LabelDrop(x),
        key: Key('drawer.label.${x.id}'),
        icon: Icon(Icons.label_outline, color: c),
        selectedIcon: Icon(Icons.label, color: c),
        label: Expanded(
          child: Row(
            children: [
              Expanded(child: Text(x.name, overflow: TextOverflow.ellipsis)),
              if (n > 0)
                Padding(
                  padding: const EdgeInsets.only(left: 8, right: 16),
                  child: Text(
                    '$n',
                    style: Theme.of(context).textTheme.labelMedium,
                  ),
                ),
            ],
          ),
        ),
      );
    }

    final hasAi = ref.watch(aiProvider) != null;
    final appUpdate = ref.watch(appUpdateProvider);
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
          const FilesScreen(),
          if (hasAi) ...const [ChatScreen(), AskScreen(), DigestScreen()],
          if (outboxCount > 0) const OutboxScreen(),
          if (appUpdate != null) null,
          const AccountsScreen(),
          const SettingsScreen(),
          const AdminScreen(),
        ];
        final page = extras[i - extraBase];
        if (page != null) {
          push(page);
        } else {
          offerAppUpdate(context, ref);
        }
      },
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(28, 20, 16, 12),
          child: Row(
            children: [
              MailmuxMark(color: Theme.of(context).colorScheme.primary),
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
        ...shownFolders.map(folderDest),
        if (shownLabels.isNotEmpty) ...[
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
          ...shownLabels.map(labelDest),
        ],
        if (anyHidden)
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12),
            child: InkWell(
              key: const Key('drawer.more'),
              borderRadius: Corners.of(context, 28),
              onTap: () => ref.read(drawerMoreOpenProvider.notifier).toggle(),
              child: SizedBox(
                height: 56,
                child: Row(
                  children: [
                    const SizedBox(width: 16),
                    AnimatedRotation(
                      turns: moreOpen ? 0.5 : 0,
                      duration: Durations.medium2,
                      child: const Icon(Icons.expand_more),
                    ),
                    const SizedBox(width: 12),
                    Text(
                      l.foldersAndLabelsHidden,
                      style: Theme.of(context).textTheme.labelLarge,
                    ),
                  ],
                ),
              ),
            ),
          ),
        if (moreOpen) ...[
          ...hiddenFolders.map(folderDest),
          ...hiddenLabels.map(labelDest),
        ],
        const Padding(
          padding: EdgeInsets.symmetric(horizontal: 28),
          child: Divider(),
        ),
        Padding(
          padding: const EdgeInsets.fromLTRB(28, 4, 12, 0),
          child: Row(
            children: [
              Expanded(
                child: Text(
                  l.labelsSection,
                  style: Theme.of(context).textTheme.titleSmall,
                ),
              ),
              IconButton(
                key: const Key('drawer.labels.add'),
                tooltip: l.labelNew,
                icon: const Icon(Icons.add),
                onPressed: () => editLabel(context, ref),
              ),
            ],
          ),
        ),
        ...ownLabels.map(ownLabelDest),
        if (smart.isNotEmpty) ...[
          const Padding(
            padding: EdgeInsets.symmetric(horizontal: 28, vertical: 4),
            child: Divider(),
          ),
          Padding(
            padding: const EdgeInsets.fromLTRB(28, 8, 16, 8),
            child: Text(
              l.smartFolders,
              style: Theme.of(context).textTheme.titleSmall,
            ),
          ),
          for (final f in smart)
            NavigationDrawerDestination(
              key: Key('drawer.smart.${f.id}'),
              icon: const Icon(Icons.saved_search),
              label: Flexible(
                child: Text(f.name, overflow: TextOverflow.ellipsis),
              ),
            ),
        ],
        const Padding(
          padding: EdgeInsets.symmetric(horizontal: 28, vertical: 4),
          child: Divider(),
        ),
        NavigationDrawerDestination(
          key: const Key('drawer.files'),
          icon: const Icon(Icons.attach_file),
          label: Text(l.files),
        ),
        if (hasAi) ...[
          NavigationDrawerDestination(
            key: const Key('drawer.chat'),
            icon: const Icon(Icons.auto_awesome_outlined),
            label: Text(l.chatTitle),
          ),
          NavigationDrawerDestination(
            key: const Key('drawer.ask'),
            icon: const Icon(Icons.question_answer_outlined),
            label: Text(l.askTitle),
          ),
          NavigationDrawerDestination(
            key: const Key('drawer.digest'),
            icon: const Icon(Icons.auto_awesome_outlined),
            label: Text(l.digestTitle),
          ),
        ],
        if (outboxCount > 0)
          NavigationDrawerDestination(
            key: const Key('drawer.outbox'),
            icon: Badge.count(
              count: outboxCount,
              child: const Icon(Icons.outbox_outlined),
            ),
            label: Text(l.outbox),
          ),
        if (appUpdate != null)
          NavigationDrawerDestination(
            key: const Key('drawer.appUpdate'),
            icon: const Badge(child: Icon(Icons.system_update_alt)),
            label: Flexible(
              child: Text(l.appUpdate, overflow: TextOverflow.ellipsis),
            ),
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
            icon: Badge(
              isLabelVisible: ref.watch(
                liveEventsProvider.select((s) => s.update.version != null),
              ),
              child: const Icon(Icons.admin_panel_settings_outlined),
            ),
            label: Text(l.admin),
          ),
      ],
    );
  }
}
