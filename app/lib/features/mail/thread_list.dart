import 'dart:async';

import 'dart:math';

import '../../core/haptics.dart';
import '../../core/motion/motion.dart';
import '../../core/widgets/sender_avatar.dart';

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/util/dates.dart';
import '../../core/util/highlight.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../accounts/address_marks.dart';
import 'arrange.dart';
import 'destroy.dart';
import '../../core/offline/letters.dart';
import '../../core/offline/offline_cache.dart';
import 'drafts_section.dart';
import 'compose_actions.dart';
import 'mail_controllers.dart';
import 'mail_drag.dart';
import 'mail_actions.dart';
import 'labels.dart';
import 'look_for_mail.dart';
import 'mail_view.dart';
import 'read_receipt.dart' show opensIcon, opensLabel;
import 'snooze.dart';
import 'tab_swipe.dart';
import 'thread_actions.dart';
import '../theme/theme_controller.dart';
import '../theme/theme_settings.dart';
import '../../core/toast/toast.dart';
import '../shell/layout_prefs.dart';
import 'file_pills.dart';
import 'trust_badge.dart';
import '../theme/own_files.dart';
import '../../core/widgets/loading.dart';

/// Scrollable thread list for [view] with pull-to-refresh and infinite scroll.
class ThreadList extends ConsumerStatefulWidget {
  const ThreadList({
    super.key,
    required this.view,
    required this.onOpen,
    this.selectedId,
  });
  final MailView view;
  final void Function(ThreadSummary thread) onOpen;
  final String? selectedId;

  @override
  ConsumerState<ThreadList> createState() => _ThreadListState();
}

class _ThreadListState extends ConsumerState<ThreadList> {
  final _scroll = ScrollController();

  /// A mouse drags a row to a folder; it does not swipe it.
  var _mouse = false;
  void _pointer(PointerEvent e) {
    final mouse = e.kind == PointerDeviceKind.mouse;
    if (mouse != _mouse) setState(() => _mouse = mouse);
  }

  // Row motion: rows that left the list since the last build collapse in
  // place, rows that arrived above the end grow in. Swiped rows already
  // animated through Dismissible.
  List<ThreadSummary> _prev = const [];
  MailView? _prevView;
  final _leaving = <String, ({ThreadSummary thread, String? after})>{};
  final _entering = <String>{};
  Timer? _waves;
  final _dismissed = <String>{};

  /// The rows of the last build, by thread.
  List<String> _shown = const [];

  /// A row in view that keeps its place in [items]: what the list must not
  /// move when rows come or go above it. Null at the top of the list, where
  /// new mail should push the rest down.
  ({String id, double height})? _anchor(List<ThreadSummary> items) {
    final list = context.findRenderObject();
    if (list is! RenderBox || !list.hasSize || !_scroll.hasClients) return null;
    if (_scroll.offset <= 0) return null;
    final dates = {for (final t in _prev) t.id: t.lastDateRaw};
    final stays = {
      for (final t in items)
        if (dates.containsKey(t.id) && dates[t.id] == t.lastDateRaw) t.id,
    };
    ({String id, double height, double top})? best;
    void visit(Element e) {
      final key = e.widget.key;
      if (key is ValueKey<String> && stays.contains(key.value)) {
        final box = e.findRenderObject();
        if (box is RenderBox && box.attached && box.hasSize) {
          final top = box.localToGlobal(Offset.zero, ancestor: list).dy;
          if (top + box.size.height > 0 &&
              top < (best?.top ?? double.infinity)) {
            best = (id: key.value, height: box.size.height, top: top);
          }
        }
        return;
      }
      e.visitChildren(visit);
    }

    (context as Element).visitChildren(visit);
    final b = best;
    return b == null ? null : (id: b.id, height: b.height);
  }

  List<({ThreadSummary thread, bool leaving})> _rows(
    List<ThreadSummary> items,
  ) {
    final animate = _prevView == widget.view && !reduceMotion(context);
    final now = {for (final t in items) t.id};
    final changed = _prevView == widget.view && !identical(items, _prev);
    final keep = changed ? _anchor(items) : null;
    _dismissed.removeWhere(now.contains);
    if (!animate) {
      _leaving.clear();
      _entering.clear();
    } else if (!identical(items, _prev)) {
      String? anchor;
      for (final t in _prev) {
        if (now.contains(t.id)) {
          anchor = t.id;
        } else if (!_dismissed.contains(t.id) && !_leaving.containsKey(t.id)) {
          _leaving[t.id] = (thread: t, after: anchor);
        }
      }
      // Those below the screen would collapse in waves as they move up.
      if (_leaving.isNotEmpty) {
        _waves?.cancel();
        _waves = Timer(Durations.long2, () {
          if (_leaving.isNotEmpty) setState(_leaving.clear);
        });
      }
      final before = {for (final t in _prev) t.id};
      final lastKept = items.lastIndexWhere((t) => before.contains(t.id));
      for (var i = 0; i < lastKept; i++) {
        if (!before.contains(items[i].id)) _entering.add(items[i].id);
      }
      _leaving.removeWhere((id, _) => now.contains(id));
      if (keep != null) {
        // Out of sight above: no motion, which would move what is in view.
        final at = items.indexWhere((t) => t.id == keep.id);
        final above = {for (final t in items.take(at)) t.id};
        _entering.removeAll(above);
        _leaving.removeWhere(
          (_, r) => r.after == null || above.contains(r.after),
        );
      }
    }
    _prev = items;
    _prevView = widget.view;

    final after = <String?, List<ThreadSummary>>{};
    for (final e in _leaving.values) {
      (after[e.after != null && now.contains(e.after) ? e.after : null] ??= [])
          .add(e.thread);
    }
    final rows = [
      for (final t in after[null] ?? const <ThreadSummary>[])
        (thread: t, leaving: true),
      for (final t in items) ...[
        (thread: t, leaving: false),
        for (final g in after[t.id] ?? const <ThreadSummary>[])
          (thread: g, leaving: true),
      ],
    ];
    final shown = [for (final r in rows) r.thread.id];
    if (keep != null) {
      final from = _shown.indexOf(keep.id);
      final by = shown.indexOf(keep.id) - from;
      if (from >= 0 && by != 0) {
        final p = _scroll.position;
        p.correctPixels(max(0, p.pixels + by * keep.height));
      }
    }
    _shown = shown;
    return rows;
  }

  @override
  void initState() {
    super.initState();
    _scroll.addListener(_maybeLoadMore);
  }

  @override
  void dispose() {
    _waves?.cancel();
    _scroll.dispose();
    super.dispose();
  }

  void _maybeLoadMore() {
    if (_scroll.position.extentAfter < 400) {
      ref.read(threadListProvider(widget.view).notifier).loadMore();
    }
  }

  Future<void> _toggleStar(ThreadSummary t) async {
    Haptics.tick(ref);
    try {
      await ref.read(threadListProvider(widget.view).notifier).toggleStar(t);
    } on ApiException catch (e) {
      if (mounted) {
        context.toasts.error(describeError(context.l10n, e));
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final s = ref.watch(threadListProvider(widget.view));
    final ctrl = ref.read(threadListProvider(widget.view).notifier);

    // Drafts folder: Mailmux drafts first, then the providers' drafts.
    final v = widget.view;
    final group = v.groupId == null
        ? null
        : ref.watch(accountGroupByIdProvider)[v.groupId];
    final accounts = ref.watch(accountByIdProvider);
    bool inGroup(Object? account, Object? from) =>
        group == null ||
        switch (accounts[account]) {
          final a? => group.holds(a, from as String?),
          null => false,
        };
    // Written on this device and not on the server yet.
    final letters = !v.isSearch && v.folder == Folder.drafts
        ? [
            for (final x in ref.watch(lettersProvider))
              if ((v.accountId == null ||
                      x.content['account_id'] == v.accountId) &&
                  inGroup(x.content['account_id'], x.content['from']))
                x,
          ]
        : const <Letter>[];
    final newer = {for (final x in letters) ?x.draftId};
    final drafts = !v.isSearch && v.folder == Folder.drafts
        ? [
            for (final d
                in ref.watch(mailmuxDraftsProvider).value ?? const <Draft>[])
              if (!newer.contains(d.id) &&
                  (v.accountId == null || d.accountId == v.accountId) &&
                  inGroup(d.accountId, d.from))
                d,
          ]
        : const <Draft>[];
    final header = <Widget>[
      if (s.items.isNotEmpty && ref.watch(canEmptyProvider(v)))
        EmptyFolderRow(view: v),
      if (drafts.isNotEmpty || letters.isNotEmpty) ...[
        DraftsHeading(l.mailmuxDrafts),
        for (final x in letters) LetterTile(key: ValueKey(x.id), letter: x),
        for (final d in drafts) MailmuxDraftTile(key: ValueKey(d.id), draft: d),
        if (s.items.isNotEmpty) ...[
          const Divider(height: 16),
          DraftsHeading(l.providerDrafts),
        ],
      ],
    ];

    if (s.loading && s.items.isEmpty && header.isEmpty) {
      return const Loading();
    }
    if (s.error != null && s.items.isEmpty && header.isEmpty) {
      return _Message(
        icon: Icons.cloud_off,
        text: describeError(l, s.error!),
        action: FilledButton.tonal(
          onPressed: ctrl.refresh,
          child: Text(l.retry),
        ),
      );
    }

    final selection = ref.watch(threadSelectionProvider);
    final selecting = selection.isNotEmpty;
    // Rows show which of the user's addresses the mail is for.
    final mixesAccounts = ref.watch(mixesAddressesProvider(v));
    final swipes = ref.watch(swipeActionsProvider);
    final hover = [
      for (final a in ref.watch(hoverActionsProvider))
        // The row's star is always there.
        if (a != MailAction.star && actionApplies(a, v)) a,
    ];
    final rows = _rows(s.items);
    final list = RefreshIndicator(
      onRefresh: () async {
        Haptics.light(ref);
        if (header.isNotEmpty) ref.invalidate(mailmuxDraftsProvider);
        await lookForMail(context, ref, widget.view);
      },
      child: rows.isEmpty && header.isNotEmpty
          ? ListView(
              physics: const AlwaysScrollableScrollPhysics(),
              children: header,
            )
          : rows.isEmpty
          ? ListView(
              physics: const AlwaysScrollableScrollPhysics(),
              children: [
                const SizedBox(height: 80),
                _Message(
                  icon: Icons.inbox_outlined,
                  text: widget.view.isSearch
                      ? l.searchNoResults
                      : v.unread
                      ? l.unreadNone
                      : l.threadListEmpty,
                  action: v.unread
                      ? TextButton(
                          key: const Key('list.showAll'),
                          onPressed: () => ref
                              .read(selectedViewProvider.notifier)
                              .select(v.withUnread(false)),
                          child: Text(l.unreadShowAll),
                        )
                      : null,
                ),
              ],
            )
          : ListView.builder(
              controller: _scroll,
              physics: const AlwaysScrollableScrollPhysics(),
              itemCount:
                  header.length +
                  rows.length +
                  (s.hasMore || s.loadingMore ? 1 : 0),
              itemBuilder: (context, index) {
                if (index < header.length) return header[index];
                final i = index - header.length;
                if (i >= rows.length) {
                  WidgetsBinding.instance.addPostFrameCallback((_) {
                    if (mounted) ctrl.loadMore();
                  });
                  return const Padding(
                    padding: EdgeInsets.all(16),
                    child: Center(
                      child: SizedBox.square(
                        dimension: 32,
                        child: LoadingIndicator(),
                      ),
                    ),
                  );
                }
                final row = rows[i];
                final t = row.thread;
                if (row.leaving) {
                  return SizeFade(
                    key: ValueKey('leaving.${t.id}'),
                    leaving: true,
                    onDone: () => setState(() => _leaving.remove(t.id)),
                    child: ThreadTile(
                      thread: t,
                      highlight: s.highlight,
                      onTap: () {},
                      onStar: () {},
                    ),
                  );
                }
                final sel = ref.read(threadSelectionProvider.notifier);
                final tile = MailDraggable(
                  mail: () {
                    final ticked = ref.read(threadSelectionProvider);
                    final ids = ticked.contains(t.id)
                        ? sel.among(s.items)
                        : [t.id];
                    final known = {for (final x in s.items) x.id: x};
                    return DraggedMail(
                      ids: ids,
                      accountIds: ids.every(known.containsKey)
                          ? {for (final id in ids) ...known[id]!.accountIds}
                          : const {},
                      view: v,
                    );
                  },
                  title: l.subjectOf(t.subject, t.snippet),
                  child: ThreadTile(
                    key: ValueKey(t.id),
                    thread: t,
                    highlight: s.highlight,
                    selected: t.id == widget.selectedId,
                    selecting: selecting,
                    checked: selection.contains(t.id),
                    onTap: selecting
                        ? () => sel.toggle(t.id)
                        : () => widget.onOpen(t),
                    onToggleSelect: () => sel.toggle(t.id),
                    onStar: () => _toggleStar(t),
                    showAccount: mixesAccounts,
                    view: v,
                    hoverActions: hover,
                    onAction: (a) => runRowAction(context, ref, a, t, v),
                  ),
                );
                final entering = _entering.remove(t.id);
                Widget wrap(Widget w) => SizeFade(
                  key: ValueKey('row.${t.id}'),
                  appear: entering,
                  child: w,
                );
                if (selecting || v.isSearch) return wrap(tile);
                // Swipe right and left run the actions picked in Customize.
                final startOk = actionApplies(swipes.start, v);
                final endOk = actionApplies(swipes.end, v);
                if (!startOk && !endOk) return wrap(tile);
                Mailbox? moveTarget;
                DateTime? snoozeAt;
                return Dismissible(
                  key: ValueKey('swipe.${t.id}'),
                  direction: _mouse
                      ? DismissDirection.none
                      : startOk && endOk
                      ? DismissDirection.horizontal
                      : startOk
                      ? DismissDirection.startToEnd
                      : DismissDirection.endToStart,
                  background: _SwipeBackground(
                    action: swipes.start,
                    thread: t,
                    view: v,
                    alignment: Alignment.centerLeft,
                  ),
                  secondaryBackground: _SwipeBackground(
                    action: swipes.end,
                    thread: t,
                    view: v,
                    alignment: Alignment.centerRight,
                  ),
                  onUpdate: (d) {
                    // A tick when the drag crosses the action threshold, and
                    // again when it goes back under.
                    if (d.reached != d.previousReached) Haptics.tick(ref);
                  },
                  confirmDismiss: (dir) async {
                    final a = dir == DismissDirection.startToEnd
                        ? swipes.start
                        : swipes.end;
                    Haptics.light(ref);
                    switch (a) {
                      // Flags: run now, the row springs back.
                      case MailAction.toggleRead || MailAction.star:
                        await runRowAction(context, ref, a, t, v);
                        return false;
                      case MailAction.mute
                          when t.muted || v.folder != Folder.inbox:
                        await runRowAction(context, ref, a, t, v);
                        return false;
                      case MailAction.move:
                        moveTarget = await pickMoveTarget(
                          context,
                          accountIds: {...t.accountIds},
                        );
                        return moveTarget != null;
                      case MailAction.snooze:
                        snoozeAt = await pickSnoozeTime(context);
                        if (snoozeAt == null || !context.mounted) return false;
                        // Only the inbox loses the row; elsewhere it stays.
                        if (v.folder == Folder.inbox) return true;
                        await runRowAction(
                          context,
                          ref,
                          a,
                          t,
                          v,
                          snoozeAt: snoozeAt,
                        );
                        return false;
                      default:
                        return true;
                    }
                  },
                  onDismissed: (dir) {
                    _dismissed.add(t.id);
                    final a = dir == DismissDirection.startToEnd
                        ? swipes.start
                        : swipes.end;
                    runRowAction(
                      context,
                      ref,
                      a,
                      t,
                      v,
                      target: moveTarget,
                      snoozeAt: snoozeAt,
                    );
                  },
                  child: startOk && endOk
                      ? wrap(tile)
                      : TabSwipeHandle(child: wrap(tile)),
                );
              },
            ),
    );
    final bar = selecting
        ? _bulkBar(context, s.items, selection)
        : const SizedBox(width: double.infinity);
    return Column(
      children: [
        AnimatedSwitcher(
          duration: Durations.medium2,
          switchInCurve: Easing.emphasizedDecelerate,
          switchOutCurve: Easing.emphasizedAccelerate,
          transitionBuilder: (child, a) => SizeTransition(
            sizeFactor: a,
            alignment: Alignment.topCenter,
            child: FadeTransition(opacity: a, child: child),
          ),
          child: bar,
        ),
        Expanded(
          child: Listener(
            onPointerHover: _pointer,
            onPointerDown: _pointer,
            child: TabSwipeArea(view: v, child: list),
          ),
        ),
      ],
    );
  }

  Widget _bulkBar(
    BuildContext context,
    List<ThreadSummary> items,
    Set<String> selection,
  ) {
    final l = context.l10n;
    final v = widget.view;
    final sel = ref.read(threadSelectionProvider.notifier);
    final visible = items.map((t) => t.id).toList();
    final picked = sel.among(items);
    final chosen = [
      for (final t in items)
        if (selection.contains(t.id)) t,
    ];
    final accountIds =
        sel.all?.accountIds ?? {for (final t in chosen) ...t.accountIds};
    final all = chosen.length == visible.length;
    final merge = picked.length > 1 && picked.length <= 50;
    final unread = sel.all != null || chosen.any((t) => t.unread);
    final star = sel.all != null || chosen.any((t) => !t.flagged);
    final actions = threadActionButtons(
      context,
      ref,
      view: v,
      threadIds: picked,
      accountIds: accountIds,
      keyPrefix: 'bulk',
    ).cast<MotionIconButton>();
    // After Archive and Delete.
    final at = actions.indexWhere((b) => b.key == const Key('bulk.trash')) + 1;
    actions.insert(
      at,
      MotionIconButton(
        key: const Key('bulk.read'),
        tooltip: unread ? l.actionMarkRead : l.actionMarkUnread,
        icon: unread
            ? Icons.mark_email_read_outlined
            : Icons.mark_email_unread_outlined,
        onPressed: () =>
            runFlags(context, ref, threadIds: picked, seen: unread),
      ),
    );
    final bar = LayoutBuilder(
      builder: (context, size) {
        // Close, the count and the menu take their part; the actions that do
        // not fit go to the menu.
        final count = size.maxWidth < 400 ? 56 : 100;
        final room = ((size.maxWidth - 48 - count - 48) / 44).floor();
        final shown = actions.take(room.clamp(2, actions.length)).toList();
        return Row(
          children: [
            IconButton(
              tooltip: l.clearSelection,
              icon: const Icon(Icons.close),
              onPressed: sel.clear,
            ),
            const SizedBox(width: 4),
            Expanded(
              child: LayoutBuilder(
                builder: (context, size) => Text(
                  size.maxWidth < 80
                      ? '${picked.length}'
                      : l.selectedCount(picked.length),
                  semanticsLabel: l.selectedCount(picked.length),
                  style: Theme.of(context).textTheme.titleSmall,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
            ),
            ...shown,
            MenuAnchor(
              menuChildren: [
                for (final b in actions.skip(shown.length))
                  MenuItemButton(
                    key: b.key,
                    leadingIcon: Icon(b.icon),
                    onPressed: b.onPressed,
                    child: Text(b.tooltip ?? ''),
                  ),
                MenuItemButton(
                  key: const Key('bulk.star'),
                  leadingIcon: Icon(star ? Icons.star_border : Icons.star),
                  onPressed: () =>
                      runFlags(context, ref, threadIds: picked, flagged: star),
                  child: Text(star ? l.star : l.unstar),
                ),
                if (merge)
                  MenuItemButton(
                    key: const Key('bulk.merge'),
                    leadingIcon: const Icon(mergeIcon),
                    onPressed: () => mergeConversations(context, ref, picked),
                    child: Text(l.mergeThreads),
                  ),
                if (picked.length <= maxForwardMessages)
                  MenuItemButton(
                    key: const Key('bulk.forward'),
                    leadingIcon: Icon(
                      actionSettingsIcon(MailAction.forwardAttachment),
                    ),
                    onPressed: () => forwardConversations(context, ref, picked),
                    child: Text(l.forwardAsAttachment),
                  ),
                if (!all)
                  MenuItemButton(
                    key: const Key('bulk.selectAll'),
                    leadingIcon: const Icon(Icons.select_all),
                    onPressed: () => sel.setAll(visible),
                    child: Text(l.selectAll),
                  ),
              ],
              builder: (context, menu, _) => IconButton(
                key: const Key('bulk.more'),
                tooltip: l.moreActions,
                icon: const Icon(Icons.more_vert),
                onPressed: () => menu.isOpen ? menu.close() : menu.open(),
              ),
            ),
          ],
        );
      },
    );
    final more = ref.watch(threadListProvider(v).select((s) => s.hasMore));
    return Material(
      key: const Key('bulkBar'),
      color: Theme.of(context).colorScheme.secondaryContainer,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 4),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            IconButtonTheme(
              data: const IconButtonThemeData(
                style: ButtonStyle(
                  minimumSize: WidgetStatePropertyAll(Size(44, 48)),
                  padding: WidgetStatePropertyAll(EdgeInsets.zero),
                  tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                ),
              ),
              child: bar,
            ),
            if (sel.all case final a? when a.more)
              Padding(
                padding: const EdgeInsets.fromLTRB(12, 0, 12, 8),
                child: Text(l.selectedNewest(a.ids.length)),
              )
            else if (all && more && sel.all == null && !v.byMeaning)
              TextButton(
                key: const Key('bulk.everything'),
                onPressed: _gathering ? null : _selectEverything,
                child: Text(
                  v.isSearch ? l.selectEverythingFound : l.selectEverythingHere,
                ),
              ),
          ],
        ),
      ),
    );
  }

  bool _gathering = false;

  /// Also selects what the list has not loaded yet.
  Future<void> _selectEverything() async {
    final l = context.l10n;
    final toasts = context.toasts;
    final v = widget.view;
    setState(() => _gathering = true);
    try {
      final all = await ref.read(threadListProvider(v).notifier).everything();
      // Cancelled, or gone elsewhere meanwhile.
      if (mounted &&
          ref.read(selectedViewProvider) == v &&
          ref.read(threadSelectionProvider).isNotEmpty) {
        ref.read(threadSelectionProvider.notifier).setEverything(all);
      }
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    } finally {
      if (mounted) setState(() => _gathering = false);
    }
  }
}

class _SwipeBackground extends StatelessWidget {
  const _SwipeBackground({
    required this.action,
    required this.thread,
    required this.view,
    required this.alignment,
  });
  final MailAction action;
  final ThreadSummary thread;
  final MailView view;
  final Alignment alignment;

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final (bg, fg) = actionColors(cs, action, view);
    final l = context.l10n;
    final unread = thread.unread, starred = thread.flagged;
    final muted = thread.muted;
    final start = alignment == Alignment.centerLeft;
    final icon = Icon(
      actionIcon(action, view, unread: unread, starred: starred, muted: muted),
      color: fg,
    );
    final label = Text(
      actionLabel(
        l,
        action,
        view,
        unread: unread,
        starred: starred,
        muted: muted,
      ),
      style: Theme.of(context).textTheme.labelLarge?.copyWith(color: fg),
    );
    return ColoredBox(
      color: bg,
      child: Align(
        alignment: alignment,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 24),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: start
                ? [icon, const SizedBox(width: 12), label]
                : [label, const SizedBox(width: 12), icon],
          ),
        ),
      ),
    );
  }
}

class _Message extends StatelessWidget {
  const _Message({required this.icon, required this.text, this.action});
  final IconData icon;
  final String text;
  final Widget? action;

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(icon, size: 48, color: t.colorScheme.outline),
            const SizedBox(height: 12),
            Text(
              text,
              textAlign: TextAlign.center,
              style: t.textTheme.bodyLarge,
            ),
            if (action != null) ...[const SizedBox(height: 16), action!],
          ],
        ),
      ),
    );
  }
}

/// Copies the one-time code of a message.
Future<void> copyLoginCode(BuildContext context, String code) async {
  final toasts = context.toasts;
  final done = context.l10n.codeCopied;
  await Clipboard.setData(ClipboardData(text: code));
  toasts.show(done);
}

/// One row: sender picture, sender, subject, snippet, date and star. Unread
/// rows are tinted, bold and marked with a dot; read ones are muted.
class ThreadTile extends ConsumerWidget {
  const ThreadTile({
    super.key,
    required this.thread,
    required this.onTap,
    required this.onStar,
    this.onToggleSelect,
    this.highlight = const [],
    this.selected = false,
    this.selecting = false,
    this.checked = false,
    this.showAccount = false,
    this.view,
    this.hoverActions = const [],
    this.onAction,
  });

  final ThreadSummary thread;
  final VoidCallback onTap;
  final VoidCallback onStar;
  final VoidCallback? onToggleSelect;
  final List<String> highlight;
  final bool selected;

  /// Some thread is ticked: taps toggle.
  final bool selecting;
  final bool checked;

  /// The view mixes the user's addresses: mark which one the mail is for.
  final bool showAccount;

  /// The list this row is in (for what the hover buttons do there).
  final MailView? view;

  /// Buttons shown over the date while a pointer hovers the row.
  final List<MailAction> hoverActions;
  final void Function(MailAction)? onAction;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final locale = Localizations.localeOf(context).toLanguageTag();
    final density = ref.watch(themeSettingsProvider.select((s) => s.density));
    final unread = thread.unread;
    final weight = unread ? FontWeight.w700 : FontWeight.w400;
    final strong = unread ? cs.onSurface : cs.onSurfaceVariant;
    final hl = TextStyle(
      backgroundColor: cs.tertiaryContainer,
      color: cs.onTertiaryContainer,
    );
    final hoverTint = cs.onSurface.withValues(alpha: 0.06);
    final background = selected || checked
        ? cs.secondaryContainer
        : unread
        ? Color.alphaBlend(cs.primary.withValues(alpha: 0.07), cs.surface)
        : cs.surface;
    // Over the user's own picture the pane stays visible.
    final row = !BackdropArea.isBehind(context) || selected || checked
        ? background
        : cs.primary.withValues(alpha: unread ? 0.07 : 0);

    Color? badge;
    Color? mark;
    AvatarShape? shape;
    final marks = ref.watch(markStyleProvider);
    if (showAccount && thread.accountIds.isNotEmpty) {
      final id = thread.own?.accountId ?? thread.accountIds.first;
      final acc = ref.watch(accountByIdProvider)[id];
      mark = acc == null
          ? Color(colorForId(id))
          : ref.watch(addressColorsProvider).of(acc, thread.own?.address);
      if (marks.contains(MarkStyle.dot)) badge = mark;
      if (acc != null && marks.contains(MarkStyle.shape)) {
        shape = ref
            .watch(addressColorsProvider)
            .shapeOf(acc, thread.own?.address);
      }
    }

    final who = thread.to.isNotEmpty
        ? l.rowTo(thread.to.join(', '))
        : thread.participants.isEmpty
        ? l.noSender
        : thread.participants.join(', ');
    final subject = l.subjectOf(thread.subject, thread.snippet);
    final chips = labelChips(ref, thread.labels, view);

    Widget avatar(double size) => Tooltip(
      message: l.selectThread,
      child: InkResponse(
        key: Key('select.${thread.id}'),
        onTap: onToggleSelect,
        radius: size * 0.65,
        child: SenderAvatar(
          key: Key('avatar.${thread.id}'),
          address: thread.avatarAddr,
          name: thread.avatarName,
          // A scam's own domain can pass DMARC: no brand logo for it then.
          verified: thread.avatarVerified && !thread.risky,
          size: size,
          selected: checked,
          badge: badge,
          badgeBorder: background,
          shape: shape,
        ),
      ),
    );

    final dot = AnimatedSize(
      duration: Durations.short4,
      curve: Curves.easeOutBack,
      child: unread
          ? Padding(
              key: Key('unread.${thread.id}'),
              padding: const EdgeInsets.only(right: 6),
              child: Container(
                width: 8,
                height: 8,
                decoration: BoxDecoration(
                  color: cs.primary,
                  shape: BoxShape.circle,
                ),
              ),
            )
          : const SizedBox.shrink(),
    );
    final sender = Text(
      who,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
      style: theme.textTheme.titleSmall?.copyWith(
        fontWeight: weight,
        color: strong,
      ),
    );
    final pills = thread.files.isNotEmpty && ref.watch(filePillsProvider);
    final files = FilePills(
      thread: thread,
      canOpen: !selecting && thread.trust != 'suspicious',
    );
    final meta = [
      if (thread.opens case final opens?)
        Padding(
          padding: const EdgeInsets.only(left: 4),
          child: Tooltip(
            message: opensLabel(l, opens),
            child: Icon(
              opensIcon(opens),
              key: Key('thread.opens.${thread.id}'),
              size: 16,
              color: opens == 'opened' ? cs.primary : cs.onSurfaceVariant,
            ),
          ),
        ),
      if (thread.muted)
        Padding(
          padding: const EdgeInsets.only(left: 4),
          child: Icon(
            Icons.volume_off_outlined,
            key: Key('thread.muted.${thread.id}'),
            size: 16,
            color: cs.onSurfaceVariant,
            semanticLabel: l.mutedConversation,
          ),
        ),
      if (thread.note case final note?)
        Padding(
          padding: const EdgeInsets.only(left: 4),
          child: Tooltip(
            message: note,
            child: Icon(
              Icons.sticky_note_2_outlined,
              key: Key('thread.note.${thread.id}'),
              size: 16,
              color: cs.tertiary,
            ),
          ),
        ),
      if (thread.risky)
        Padding(
          padding: const EdgeInsets.only(left: 4),
          child: Icon(
            trustIcon(thread.trust),
            key: Key('thread.trust.${thread.id}'),
            size: 16,
            color: thread.trust == 'suspicious' ? cs.error : cs.tertiary,
            semanticLabel: trustTitle(l, thread.trust),
          ),
        ),
      if (thread.messageCount > 1)
        Padding(
          padding: const EdgeInsets.only(left: 4),
          child: Text(
            '${thread.messageCount}',
            style: theme.textTheme.labelSmall?.copyWith(
              color: cs.onSurfaceVariant,
            ),
          ),
        ),
      if (thread.hasAttachments && !pills)
        Padding(
          padding: const EdgeInsets.only(left: 4),
          child: Icon(
            Icons.attach_file,
            size: 16,
            color: cs.onSurfaceVariant,
            semanticLabel: l.hasAttachments,
          ),
        ),
    ];
    // A snoozed thread shows when it comes back instead of its date.
    final snoozed = thread.snoozedUntil;
    final dateStyle = theme.textTheme.labelMedium?.copyWith(
      fontWeight: weight,
      color: snoozed != null
          ? cs.tertiary
          : unread
          ? cs.primary
          : cs.onSurfaceVariant,
    );
    final date = snoozed != null
        ? Row(
            key: const Key('thread.snoozedUntil'),
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(Icons.snooze, size: 14, color: cs.tertiary),
              const SizedBox(width: 2),
              Text(
                formatSnooze(snoozed, locale: locale),
                semanticsLabel: l.snoozedUntil(
                  formatSnooze(snoozed, locale: locale),
                ),
                style: dateStyle,
              ),
            ],
          )
        : Text(
            formatRelativeDate(thread.lastDate, locale: locale),
            style: dateStyle,
          );
    final subjectStyle = theme.textTheme.bodyMedium?.copyWith(
      fontWeight: weight,
      color: strong,
    );
    final snippetStyle = theme.textTheme.bodySmall?.copyWith(
      color: cs.onSurfaceVariant,
    );
    // In one-line rows the star must not set the row's height.
    Widget star({bool tight = false, String key = 'star'}) => IconButton(
      key: Key('$key.${thread.id}'),
      tooltip: thread.flagged ? l.unstar : l.star,
      isSelected: thread.flagged,
      visualDensity: tight || density == AppDensity.compact
          ? VisualDensity.compact
          : null,
      icon: PopOnChange(
        value: thread.flagged,
        child: Icon(Icons.star_border, color: cs.onSurfaceVariant),
      ),
      selectedIcon: PopOnChange(
        value: thread.flagged,
        child: Icon(Icons.star, color: Colors.amber.shade700),
      ),
      onPressed: onStar,
    );

    final code = thread.risky ? null : thread.code;
    Widget copyCode(String code) => FilledButton.tonal(
      key: Key('code.${thread.id}'),
      style: FilledButton.styleFrom(visualDensity: VisualDensity.compact),
      onPressed: () => copyLoginCode(context, code),
      child: Text(l.copyCode(code)),
    );

    // Two or three lines in a narrow list; one line across a wide one.
    Widget stacked() {
      final pad = switch (density) {
        AppDensity.comfortable => 14.0,
        AppDensity.standard => 10.0,
        AppDensity.compact => 6.0,
      };
      return Padding(
        padding: EdgeInsets.fromLTRB(12, pad, 4, pad),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Padding(
              padding: const EdgeInsets.only(top: 2, right: 12),
              child: avatar(density == AppDensity.compact ? 32 : 40),
            ),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      dot,
                      Expanded(child: sender),
                      ...meta,
                      const SizedBox(width: 8),
                      date,
                    ],
                  ),
                  const SizedBox(height: 2),
                  Row(
                    children: [
                      ...chips,
                      Expanded(
                        child: Text.rich(
                          TextSpan(
                            children: highlightSpans(subject, highlight, hl),
                          ),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: subjectStyle,
                        ),
                      ),
                    ],
                  ),
                  if (density != AppDensity.compact)
                    Text.rich(
                      TextSpan(
                        children: highlightSpans(thread.snippet, highlight, hl),
                      ),
                      maxLines: density == AppDensity.comfortable ? 2 : 1,
                      overflow: TextOverflow.ellipsis,
                      style: snippetStyle,
                    ),
                  if (pills)
                    Padding(
                      padding: const EdgeInsets.only(top: 6),
                      child: files,
                    ),
                  if (code != null)
                    Padding(
                      padding: const EdgeInsets.only(top: 6),
                      child: copyCode(code),
                    ),
                ],
              ),
            ),
            star(),
          ],
        ),
      );
    }

    Widget wide() {
      final pad = switch (density) {
        AppDensity.comfortable => 12.0,
        AppDensity.standard => 6.0,
        AppDensity.compact => 0.0,
      };
      return Padding(
        padding: EdgeInsets.fromLTRB(12, pad, 12, pad),
        child: Row(
          children: [
            avatar(density == AppDensity.comfortable ? 36 : 28),
            const SizedBox(width: 12),
            SizedBox(
              width: 200,
              child: Row(
                children: [
                  dot,
                  Expanded(child: sender),
                  ...meta,
                ],
              ),
            ),
            const SizedBox(width: 16),
            ...chips,
            Expanded(
              child: Text.rich(
                TextSpan(
                  children: [
                    ...highlightSpans(subject, highlight, hl),
                    if (thread.snippet.isNotEmpty)
                      TextSpan(text: '  —  ', style: snippetStyle),
                    TextSpan(
                      style: snippetStyle,
                      children: highlightSpans(thread.snippet, highlight, hl),
                    ),
                  ],
                ),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: subjectStyle,
              ),
            ),
            const SizedBox(width: 12),
            if (pills) ...[files, const SizedBox(width: 12)],
            if (code != null) ...[copyCode(code), const SizedBox(width: 12)],
            date,
            star(tight: true),
          ],
        ),
      );
    }

    return Semantics(
      selected: selected || checked,
      label: unread ? l.unreadThreadLabel : null,
      child: AnimatedContainer(
        duration: Durations.medium2,
        curve: Curves.easeOutCubic,
        color: row,
        child: Material(
          type: MaterialType.transparency,
          child: InkWell(
            onTap: onTap,
            onLongPress: onToggleSelect,
            hoverColor: hoverTint,
            child: _HoverButtons(
              enabled:
                  hoverActions.isNotEmpty && onAction != null && !selecting,
              background: Color.alphaBlend(hoverTint, background),
              buttons: [
                for (final a in hoverActions)
                  IconButton(
                    key: Key('hover.${a.id}.${thread.id}'),
                    visualDensity: VisualDensity.compact,
                    iconSize: 20,
                    tooltip: actionLabel(
                      l,
                      a,
                      view ?? MailView.unifiedInbox,
                      unread: unread,
                      starred: thread.flagged,
                      muted: thread.muted,
                    ),
                    icon: Icon(
                      actionIcon(
                        a,
                        view ?? MailView.unifiedInbox,
                        unread: unread,
                        starred: thread.flagged,
                        muted: thread.muted,
                      ),
                    ),
                    onPressed: () => onAction!(a),
                  ),
                star(tight: true, key: 'hover.star'),
              ],
              child: AddressMark(
                key: Key('mark.${thread.id}'),
                color: mark,
                style: marks,
                child: LayoutBuilder(
                  builder: (context, box) =>
                      box.maxWidth >= wideRowWidth ? wide() : stacked(),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Rows at least this wide put sender, subject and snippet on one line.
const wideRowWidth = 720.0;

/// Shows [buttons] over the right end of [child] while a mouse pointer is
/// over it (touch screens never hover, so phones keep the plain row).
class _HoverButtons extends StatefulWidget {
  const _HoverButtons({
    required this.enabled,
    required this.background,
    required this.buttons,
    required this.child,
  });
  final bool enabled;
  final Color background;
  final List<Widget> buttons;
  final Widget child;

  @override
  State<_HoverButtons> createState() => _HoverButtonsState();
}

class _HoverButtonsState extends State<_HoverButtons> {
  bool _hover = false;

  @override
  Widget build(BuildContext context) {
    if (!widget.enabled) return widget.child;
    final show = _hover;
    return MouseRegion(
      onEnter: (_) => setState(() => _hover = true),
      onExit: (_) => setState(() => _hover = false),
      child: Stack(
        children: [
          widget.child,
          Positioned(
            top: 0,
            bottom: 0,
            right: 0,
            child: IgnorePointer(
              ignoring: !show,
              child: AnimatedOpacity(
                opacity: show ? 1 : 0,
                duration: reduceMotion(context)
                    ? Duration.zero
                    : Durations.short4,
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    // Soft edge over the text the buttons cover.
                    Container(
                      width: 24,
                      decoration: BoxDecoration(
                        gradient: LinearGradient(
                          colors: [
                            widget.background.withValues(alpha: 0),
                            widget.background,
                          ],
                        ),
                      ),
                    ),
                    ColoredBox(
                      color: widget.background,
                      child: Padding(
                        padding: const EdgeInsets.only(right: 4),
                        child: Row(
                          crossAxisAlignment: CrossAxisAlignment.center,
                          children: widget.buttons,
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}
