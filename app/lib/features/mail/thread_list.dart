import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/util/dates.dart';
import '../../core/util/highlight.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import 'drafts_section.dart';
import 'mail_controllers.dart';
import 'mail_view.dart';
import 'thread_actions.dart';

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

  @override
  void initState() {
    super.initState();
    _scroll.addListener(_maybeLoadMore);
  }

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  void _maybeLoadMore() {
    if (_scroll.position.extentAfter < 400) {
      ref.read(threadListProvider(widget.view).notifier).loadMore();
    }
  }

  Future<void> _toggleStar(ThreadSummary t) async {
    try {
      await ref.read(threadListProvider(widget.view).notifier).toggleStar(t);
    } on ApiException catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text(describeError(context.l10n, e))));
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
    final drafts = !v.isSearch && v.folder == Folder.drafts
        ? [
            for (final d
                in ref.watch(mailmuxDraftsProvider).value ?? const <Draft>[])
              if (v.accountId == null || d.accountId == v.accountId) d,
          ]
        : const <Draft>[];
    final header = <Widget>[
      if (drafts.isNotEmpty) ...[
        DraftsHeading(l.mailmuxDrafts),
        for (final d in drafts) MailmuxDraftTile(key: ValueKey(d.id), draft: d),
        if (s.items.isNotEmpty) ...[
          const Divider(height: 16),
          DraftsHeading(l.providerDrafts),
        ],
      ],
    ];

    if (s.loading && s.items.isEmpty && header.isEmpty) {
      return const Center(child: LoadingIndicator());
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
    final ops = opsForView(v);
    final list = RefreshIndicator(
      onRefresh: () async {
        if (header.isNotEmpty) ref.invalidate(mailmuxDraftsProvider);
        await ctrl.refresh();
      },
      child: s.items.isEmpty && header.isNotEmpty
          ? ListView(
              physics: const AlwaysScrollableScrollPhysics(),
              children: header,
            )
          : s.items.isEmpty
          ? ListView(
              physics: const AlwaysScrollableScrollPhysics(),
              children: [
                const SizedBox(height: 80),
                _Message(
                  icon: Icons.inbox_outlined,
                  text: widget.view.isSearch
                      ? l.searchNoResults
                      : l.threadListEmpty,
                ),
              ],
            )
          : ListView.builder(
              controller: _scroll,
              physics: const AlwaysScrollableScrollPhysics(),
              itemCount:
                  header.length +
                  s.items.length +
                  (s.hasMore || s.loadingMore ? 1 : 0),
              itemBuilder: (context, index) {
                if (index < header.length) return header[index];
                final i = index - header.length;
                if (i >= s.items.length) {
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
                final t = s.items[i];
                final sel = ref.read(threadSelectionProvider.notifier);
                final tile = ThreadTile(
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
                );
                if (selecting || ops.isEmpty || v.isSearch) return tile;
                // Swipe either way for the view's main action (archive in
                // the inbox, restore in Trash, ...).
                return Dismissible(
                  key: ValueKey('swipe.${t.id}'),
                  background: _SwipeBackground(
                    icon: opIcon(ops.first, v),
                    alignment: Alignment.centerLeft,
                  ),
                  secondaryBackground: _SwipeBackground(
                    icon: opIcon(ops.first, v),
                    alignment: Alignment.centerRight,
                  ),
                  onDismissed: (_) => runThreadAction(
                    context,
                    ref,
                    threadIds: [t.id],
                    op: ops.first,
                  ),
                  child: tile,
                );
              },
            ),
    );
    if (!selecting) return list;
    final visible = s.items.map((t) => t.id).toList();
    final picked = [
      for (final id in visible)
        if (selection.contains(id)) id,
    ];
    final accountIds = {
      for (final t in s.items)
        if (selection.contains(t.id)) ...t.accountIds,
    };
    return Column(
      children: [
        Material(
          key: const Key('bulkBar'),
          color: Theme.of(context).colorScheme.secondaryContainer,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 4),
            child: Row(
              children: [
                IconButton(
                  tooltip: l.clearSelection,
                  icon: const Icon(Icons.close),
                  onPressed: ref.read(threadSelectionProvider.notifier).clear,
                ),
                Expanded(
                  child: Text(
                    l.selectedCount(picked.length),
                    style: Theme.of(context).textTheme.titleSmall,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
                if (picked.length < visible.length)
                  IconButton(
                    key: const Key('bulk.selectAll'),
                    tooltip: l.selectAll,
                    icon: const Icon(Icons.select_all),
                    onPressed: () => ref
                        .read(threadSelectionProvider.notifier)
                        .setAll(visible),
                  ),
                ...threadActionButtons(
                  context,
                  ref,
                  view: v,
                  threadIds: picked,
                  accountIds: accountIds,
                  keyPrefix: 'bulk',
                ),
              ],
            ),
          ),
        ),
        Expanded(child: list),
      ],
    );
  }
}

class _SwipeBackground extends StatelessWidget {
  const _SwipeBackground({required this.icon, required this.alignment});
  final IconData icon;
  final Alignment alignment;

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    return ColoredBox(
      color: cs.primaryContainer,
      child: Align(
        alignment: alignment,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 24),
          child: Icon(icon, color: cs.onPrimaryContainer),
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

/// One row: account dots, participants, subject + snippet, date, star.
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
  });

  final ThreadSummary thread;
  final VoidCallback onTap;
  final VoidCallback onStar;
  final VoidCallback? onToggleSelect;
  final List<String> highlight;
  final bool selected;

  /// Some thread is ticked: show checkboxes, taps toggle.
  final bool selecting;
  final bool checked;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final accounts = ref.watch(accountByIdProvider);
    final locale = Localizations.localeOf(context).toLanguageTag();
    final unread = thread.unread;
    final weight = unread ? FontWeight.w700 : FontWeight.w400;
    final hl = TextStyle(
      backgroundColor: cs.tertiaryContainer,
      color: cs.onTertiaryContainer,
    );

    final who = thread.participants.isEmpty
        ? l.noSender
        : thread.participants.join(', ');
    final subject = thread.subject.isEmpty ? l.noSubject : thread.subject;

    return Semantics(
      selected: selected || checked,
      label: unread ? l.unreadThreadLabel : null,
      child: Material(
        color: selected || checked ? cs.secondaryContainer : Colors.transparent,
        child: InkWell(
          onTap: onTap,
          onLongPress: onToggleSelect,
          child: Padding(
            padding: EdgeInsets.symmetric(
              horizontal: 12,
              vertical: 10 + theme.visualDensity.vertical * 2,
            ),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                if (selecting)
                  Padding(
                    padding: const EdgeInsets.only(right: 2),
                    child: Checkbox(
                      key: Key('select.${thread.id}'),
                      value: checked,
                      onChanged: (_) => onToggleSelect?.call(),
                    ),
                  )
                else
                  Tooltip(
                    message: l.selectThread,
                    child: InkWell(
                      key: Key('select.${thread.id}'),
                      onTap: onToggleSelect,
                      customBorder: const CircleBorder(),
                      child: Padding(
                        padding: const EdgeInsets.fromLTRB(4, 0, 4, 4),
                        child: Padding(
                          padding: const EdgeInsets.only(top: 6, right: 10),
                          child: Column(
                            children: [
                              for (final id in thread.accountIds.take(3))
                                Padding(
                                  padding: const EdgeInsets.only(bottom: 3),
                                  child: Tooltip(
                                    message: accounts[id]?.label ?? '',
                                    child: Container(
                                      key: Key('dot.$id'),
                                      width: 8,
                                      height: 8,
                                      decoration: BoxDecoration(
                                        color: Color(
                                          accounts[id]?.colorValue ??
                                              colorForId(id),
                                        ),
                                        shape: BoxShape.circle,
                                      ),
                                    ),
                                  ),
                                ),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Row(
                        children: [
                          Expanded(
                            child: Text(
                              who,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: theme.textTheme.titleSmall?.copyWith(
                                fontWeight: weight,
                              ),
                            ),
                          ),
                          if (thread.messageCount > 1)
                            Padding(
                              padding: const EdgeInsets.only(left: 4),
                              child: Text(
                                '${thread.messageCount}',
                                style: theme.textTheme.labelSmall,
                              ),
                            ),
                          if (thread.hasAttachments)
                            Padding(
                              padding: const EdgeInsets.only(left: 4),
                              child: Icon(
                                Icons.attach_file,
                                size: 16,
                                semanticLabel: l.hasAttachments,
                              ),
                            ),
                          const SizedBox(width: 8),
                          Text(
                            formatRelativeDate(thread.lastDate, locale: locale),
                            style: theme.textTheme.labelMedium?.copyWith(
                              fontWeight: weight,
                              color: unread ? cs.primary : cs.onSurfaceVariant,
                            ),
                          ),
                        ],
                      ),
                      const SizedBox(height: 2),
                      Text.rich(
                        TextSpan(
                          children: highlightSpans(subject, highlight, hl),
                        ),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: theme.textTheme.bodyMedium?.copyWith(
                          fontWeight: weight,
                        ),
                      ),
                      Text.rich(
                        TextSpan(
                          children: highlightSpans(
                            thread.snippet,
                            highlight,
                            hl,
                          ),
                        ),
                        maxLines: 2,
                        overflow: TextOverflow.ellipsis,
                        style: theme.textTheme.bodySmall?.copyWith(
                          color: cs.onSurfaceVariant,
                        ),
                      ),
                    ],
                  ),
                ),
                IconButton(
                  key: Key('star.${thread.id}'),
                  tooltip: thread.flagged ? l.unstar : l.star,
                  isSelected: thread.flagged,
                  icon: const Icon(Icons.star_border),
                  selectedIcon: Icon(Icons.star, color: Colors.amber.shade700),
                  onPressed: onStar,
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
