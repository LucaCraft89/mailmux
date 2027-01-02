import '../../core/motion/motion.dart';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../accounts/folders.dart';
import '../auth/session_controller.dart';
import 'after_action.dart';
import 'mail_controllers.dart';
import 'mail_view.dart';
import 'destroy.dart';
import 'labels.dart';
import 'tabs.dart';
import 'snooze.dart';
import '../../core/toast/toast.dart';
import '../../core/widgets/loading.dart';

/// Conversation actions that make sense from [view], in toolbar order.
/// `move` is always offered last (it opens a picker).
List<ThreadOp> opsForView(MailView view) => view.isMailbox || view.isLabel
    ? const [ThreadOp.trash, ThreadOp.spam]
    : switch (view.folder) {
        Folder.inbox || Folder.starred || Folder.snoozed => const [
          ThreadOp.archive,
          ThreadOp.trash,
          ThreadOp.spam,
        ],
        Folder.archive => const [ThreadOp.inbox, ThreadOp.trash, ThreadOp.spam],
        Folder.trash => const [ThreadOp.inbox],
        Folder.spam => const [ThreadOp.inbox, ThreadOp.trash],
        Folder.sent || Folder.drafts => const [ThreadOp.trash],
        null => const [ThreadOp.archive, ThreadOp.trash, ThreadOp.spam],
      };

/// A label rather than a folder: a conversation can carry several and keeps
/// its folder (Gmail labels, Outlook categories).
bool isLabel(Mailbox m, String provider) => switch (provider) {
  'gmail' => m.role == 'custom',
  'graph' => m.remoteId.startsWith(outlookCategoryPrefix),
  _ => false,
};

/// Remote-id prefix of Outlook categories (adding one does not move mail).
const outlookCategoryPrefix = 'category:';

/// The label the current view shows, or null when it is not a label.
final viewLabelProvider = Provider.autoDispose<Mailbox?>((ref) {
  final view = ref.watch(selectedViewProvider);
  final id = view.mailboxId;
  if (id == null) return null;
  final boxes = ref.watch(mailboxesProvider).value ?? const <Mailbox>[];
  final m = boxes.where((b) => b.id == id).firstOrNull;
  if (m == null) return null;
  final provider = ref.watch(accountByIdProvider)[m.accountId]?.provider;
  return provider != null && isLabel(m, provider) ? m : null;
});

IconData opIcon(ThreadOp op, MailView view) => switch (op) {
  ThreadOp.archive => Icons.archive_outlined,
  ThreadOp.trash => Icons.delete_outline,
  ThreadOp.spam => Icons.report_outlined,
  ThreadOp.inbox =>
    view.folder == Folder.spam
        ? Icons.report_off_outlined
        : Icons.move_to_inbox,
  ThreadOp.move => Icons.drive_file_move_outlined,
  ThreadOp.unlabel => Icons.label_off_outlined,
  ThreadOp.destroy => Icons.delete_forever_outlined,
};

String opLabel(AppLocalizations l, ThreadOp op, MailView view) => switch (op) {
  ThreadOp.archive => l.actionArchive,
  ThreadOp.trash => l.actionTrash,
  ThreadOp.spam => l.actionSpam,
  ThreadOp.inbox =>
    view.folder == Folder.spam ? l.actionNotSpam : l.actionRestore,
  ThreadOp.move => l.actionMoveTo,
  ThreadOp.unlabel => l.actionRemoveLabel,
  ThreadOp.destroy => l.actionDestroy,
};

/// From here on an action on many conversations shows how far it is.
const _many = 500;

/// Asks before an action on more conversations than anyone looked at.
Future<bool> confirmMany(BuildContext context, int n, String action) async {
  if (n <= ThreadListController.maxPage) return true;
  final l = context.l10n;
  return await showDialog<bool>(
        context: context,
        builder: (ctx) => AlertDialog(
          title: Text(action),
          content: Text(l.confirmMany(n)),
          actions: [
            TextButton(
              onPressed: () => Navigator.of(ctx).pop(false),
              child: Text(l.cancel),
            ),
            FilledButton(
              key: const Key('many.confirm'),
              onPressed: () => Navigator.of(ctx).pop(true),
              child: Text(action),
            ),
          ],
        ),
      ) ??
      false;
}

/// Marks every conversation of [view] read, also what the list has not loaded.
Future<void> markAllRead(
  BuildContext context,
  WidgetRef ref,
  MailView view,
) async {
  final l = context.l10n;
  final toasts = context.toasts;
  try {
    final all = await ref
        .read(threadListProvider(view).notifier)
        .everything(unread: true);
    if (!context.mounted || ref.read(selectedViewProvider) != view) return;
    if (all.ids.isEmpty) {
      toasts.show(l.actionNothingChanged);
      return;
    }
    await runFlags(context, ref, threadIds: all.ids, seen: true);
  } on ApiException catch (e) {
    toasts.error(describeError(l, e));
  }
}

/// Keeps one toast about how far an action on [n] conversations is.
void Function(int)? _progress(
  ToastController toasts,
  AppLocalizations l,
  int n,
  Key key,
) {
  if (n <= _many) return null;
  int? id;
  return (done) {
    final text = l.progressOf(done, n);
    if (id case final i? when toasts.contains(i)) {
      toasts.update(i, (t) => t.copyWith(message: text));
    } else {
      id = toasts.show(
        text,
        key: key,
        tone: ToastTone.progress,
        icon: Icons.hourglass_top,
        sticky: true,
      );
    }
  };
}

/// Marks [threadIds] read or unread, or puts their star on or off.
Future<void> runFlags(
  BuildContext context,
  WidgetRef ref, {
  required List<String> threadIds,
  bool? seen,
  bool? flagged,
}) async {
  if (threadIds.isEmpty) return;
  final l = context.l10n;
  final n = threadIds.length;
  final action = switch ((seen, flagged)) {
    (true, _) => l.actionMarkRead,
    (false, _) => l.actionMarkUnread,
    (_, true) => l.star,
    _ => l.unstar,
  };
  if (!await confirmMany(context, n, action) || !context.mounted) return;
  final container = ProviderScope.containerOf(context, listen: false);
  final toasts = context.toasts;
  final view = container.read(selectedViewProvider);
  final list = container.read(threadListProvider(view).notifier);
  final api = container.read(apiProvider);
  const key = Key('thread.action');

  container.read(threadSelectionProvider.notifier).clear();
  list.setFlagsLocally(threadIds.toSet(), seen: seen, flagged: flagged);
  final open = container.read(selectedThreadProvider);
  void refreshOpen() {
    if (open != null) container.invalidate(threadMessagesProvider(open));
  }

  try {
    final changed = await api.setManyFlags(
      threadIds,
      seen: seen,
      flagged: flagged,
      onProgress: _progress(toasts, l, n, key),
    );
    refreshOpen();
    toasts.show(
      changed.isEmpty
          ? l.actionNothingChanged
          : switch ((seen, flagged)) {
              (true, _) => l.threadsRead(changed.length),
              (false, _) => l.threadsUnread(changed.length),
              (_, true) => l.threadsStarred(changed.length),
              _ => l.threadsUnstarred(changed.length),
            },
      key: key,
      icon: switch ((seen, flagged)) {
        (true, _) => Icons.mark_email_read_outlined,
        (false, _) => Icons.mark_email_unread_outlined,
        (_, true) => Icons.star,
        _ => Icons.star_border,
      },
      action: changed.isEmpty
          ? null
          : ToastAction(l.undo, key: const Key('thread.undo'), () async {
              try {
                await api.setManyFlags(
                  changed,
                  seen: seen == null ? null : !seen,
                  flagged: flagged == null ? null : !flagged,
                  onProgress: _progress(toasts, l, changed.length, key),
                );
                toasts.show(l.undone, key: key, icon: Icons.undo);
                await list.refresh();
                refreshOpen();
              } on ApiException catch (e) {
                toasts.error(describeError(l, e), key: key);
              }
            }),
    );
  } on ApiException catch (e) {
    if (e is UnauthorizedException) {
      await container.read(sessionProvider.notifier).expire();
      return;
    }
    await list.refresh();
    toasts.error(describeError(l, e), key: key);
  }
}

/// Icon buttons for every action of [view] plus "Move to…".
List<Widget> threadActionButtons(
  BuildContext context,
  WidgetRef ref, {
  required MailView view,
  required List<String> threadIds,
  Set<String> accountIds = const {},
  String keyPrefix = 'action',
  VoidCallback? onDone,
}) {
  final l = context.l10n;
  final label = ref.watch(viewLabelProvider);
  return [
    if (label != null)
      unlabelButton(context, ref, label, threadIds, keyPrefix, onDone),
    if (view.isLabel)
      MotionIconButton(
        key: Key('$keyPrefix.removeLabel'),
        tooltip: l.actionRemoveLabel,
        icon: Icons.label_off_outlined,
        onPressed: () {
          onDone?.call();
          removeViewLabel(context, ref, threadIds);
        },
      ),
    for (final op in opsForView(view))
      MotionIconButton(
        key: Key('$keyPrefix.${op.name}'),
        tooltip: opLabel(l, op, view),
        icon: opIcon(op, view),
        onPressed: () {
          onDone?.call();
          runThreadAction(context, ref, threadIds: threadIds, op: op);
        },
      ),
    ...destroyButtons(
      context,
      ref,
      view: view,
      threadIds: threadIds,
      accountIds: accountIds,
      keyPrefix: keyPrefix,
      onDone: onDone,
    ),
    ...snoozeButtons(
      context,
      ref,
      view: view,
      threadIds: threadIds,
      keyPrefix: keyPrefix,
      onDone: onDone,
    ),
    MotionIconButton(
      key: Key('$keyPrefix.move'),
      tooltip: l.actionMoveTo,
      icon: opIcon(ThreadOp.move, view),
      onPressed: () async {
        final target = await pickMoveTarget(context, accountIds: accountIds);
        if (target == null || !context.mounted) return;
        onDone?.call();
        await runThreadAction(
          context,
          ref,
          threadIds: threadIds,
          op: ThreadOp.move,
          target: target,
        );
      },
    ),
    MotionIconButton(
      key: Key('$keyPrefix.label'),
      tooltip: l.actionLabel,
      icon: Icons.label_outline,
      onPressed: () => pickLabels(context, ref, threadIds: threadIds),
    ),
    if (view.folder == Folder.inbox &&
        !view.isSearch &&
        ref.watch(canMoveToTabProvider))
      MotionIconButton(
        key: Key('$keyPrefix.tab'),
        tooltip: l.actionMoveToTab,
        icon: Icons.tab,
        onPressed: () => moveToTab(context, ref, threadIds: threadIds),
      ),
  ];
}

/// "Remove label" for the label [label] the list shows.
Widget unlabelButton(
  BuildContext context,
  WidgetRef ref,
  Mailbox label,
  List<String> threadIds,
  String keyPrefix,
  VoidCallback? onDone,
) => MotionIconButton(
  key: Key('$keyPrefix.unlabel'),
  tooltip: context.l10n.actionRemoveLabel,
  icon: Icons.label_off_outlined,
  onPressed: () {
    onDone?.call();
    runThreadAction(
      context,
      ref,
      threadIds: threadIds,
      op: ThreadOp.unlabel,
      target: label,
    );
  },
);

/// Applies [op] to [threadIds]: drops them from the current list at once,
/// closes the reading pane if it showed one of them, and reports the result
/// in a toast (with Undo where that is possible).
///
/// With [quiet] it only speaks up when something went wrong.
///
/// Safe to call from a widget that goes away because of the action: it reads
/// providers through the container, not the widget's `ref`.
Future<void> runThreadAction(
  BuildContext context,
  WidgetRef ref, {
  required List<String> threadIds,
  required ThreadOp op,
  Mailbox? target,
  bool quiet = false,
}) async {
  if (threadIds.isEmpty) return;
  final l = context.l10n;
  // Deleting for good has asked already.
  if (op != ThreadOp.destroy) {
    final v = ref.read(selectedViewProvider);
    final sure = await confirmMany(
      context,
      threadIds.length,
      op == ThreadOp.move ? l.moveToTitle : opLabel(l, op, v),
    );
    if (!sure || !context.mounted) return;
  }
  final container = ProviderScope.containerOf(context, listen: false);
  final toasts = context.toasts;
  final view = container.read(selectedViewProvider);
  final list = container.read(threadListProvider(view).notifier);
  final ids = threadIds.toSet();

  container.read(threadSelectionProvider.notifier).clear();
  leaveThreads(container, ids);
  // Adding an Outlook category leaves the conversation where it is.
  final labels =
      op == ThreadOp.move &&
      (target?.remoteId.startsWith(outlookCategoryPrefix) ?? false);
  // Search results may still match afterwards; let the refresh decide.
  if (!view.isSearch && !labels) list.removeLocally(ids);

  // One toast for the latest action: a new one replaces it (same key).
  const key = Key('thread.action');
  void fail(Object e) => toasts.error(describeError(l, e), key: key);

  final ThreadActionResult result;
  try {
    result = await container
        .read(apiProvider)
        .threadActions(
          threadIds,
          op,
          mailboxId: target?.id,
          stays: labels,
          onProgress: _progress(toasts, l, threadIds.length, key),
        );
  } on ApiException catch (e) {
    if (e is UnauthorizedException) {
      await container.read(sessionProvider.notifier).expire();
      return;
    }
    await list.refresh();
    fail(e);
    return;
  }

  final n = threadIds.length;
  final done = switch (op) {
    ThreadOp.archive => l.threadsArchived(n),
    ThreadOp.trash => l.threadsTrashed(n),
    ThreadOp.spam => l.threadsSpammed(n),
    ThreadOp.inbox => l.threadsRestored(n),
    ThreadOp.move when labels => l.threadsLabeled(n, target?.name ?? ''),
    ThreadOp.move => l.threadsMoved(n, target?.name ?? ''),
    ThreadOp.unlabel => l.threadsUnlabeled(n, target?.name ?? ''),
    ThreadOp.destroy => l.threadsDestroyed(n),
  };
  final accounts = container.read(accountByIdProvider);
  final notes = [
    for (final s in result.skipped)
      l.actionSkipped(accounts[s.accountId]?.label ?? s.accountId, s.reason),
  ];
  if (notes.isNotEmpty ||
      result.changed == 0 ||
      threadIds.length > ThreadListController.maxPage) {
    // Partly or wholly skipped: what stayed is back in the list.
    await list.refresh();
  }
  if (quiet && notes.isEmpty) return;
  final head = result.changed == 0 ? l.actionNothingChanged : done;
  final undoable =
      result.changed > 0 &&
      (op == ThreadOp.archive ||
          op == ThreadOp.trash ||
          op == ThreadOp.spam ||
          op == ThreadOp.unlabel ||
          // An older server does not say where the mail was.
          op == ThreadOp.move && result.undo.isNotEmpty && !result.queued);
  toasts.show(
    [head, if (result.queued) l.changeQueued, ...notes].join('\n'),
    key: key,
    tone: notes.isEmpty ? ToastTone.neutral : ToastTone.error,
    icon: switch (op) {
      ThreadOp.archive => Icons.archive_outlined,
      ThreadOp.trash => Icons.delete_outline,
      ThreadOp.spam => Icons.report_outlined,
      ThreadOp.inbox => Icons.move_to_inbox_outlined,
      ThreadOp.move when labels => Icons.label_outline,
      ThreadOp.move => Icons.drive_file_move_outline,
      ThreadOp.unlabel => Icons.label_off_outlined,
      ThreadOp.destroy => Icons.delete_forever_outlined,
    },
    action: undoable
        ? ToastAction(l.undo, key: const Key('thread.undo'), () async {
            try {
              if (result.undo.isNotEmpty && !result.queued) {
                int? id;
                await container
                    .read(apiProvider)
                    .restore(
                      result.undo,
                      onProgress: (left) {
                        final text = l.undoing(left);
                        if (id case final i? when toasts.contains(i)) {
                          toasts.update(i, (t) => t.copyWith(message: text));
                        } else {
                          id = toasts.show(
                            text,
                            key: key,
                            tone: ToastTone.progress,
                            icon: Icons.undo,
                            sticky: true,
                          );
                        }
                      },
                    );
                await list.refresh();
                toasts.show(l.undone, key: key, icon: Icons.undo);
                return;
              }
              // Undo "remove label" by putting the label back.
              final relabel = op == ThreadOp.unlabel;
              await container
                  .read(apiProvider)
                  .threadActions(
                    threadIds,
                    relabel ? ThreadOp.move : ThreadOp.inbox,
                    mailboxId: relabel ? target?.id : null,
                  );
              await list.refresh();
              toasts.show(
                relabel
                    ? l.threadsLabeled(n, target?.name ?? '')
                    : l.threadsRestored(n),
                key: key,
                icon: relabel
                    ? Icons.label_outline
                    : Icons.move_to_inbox_outlined,
              );
            } on ApiException catch (e) {
              fail(e);
            }
          })
        : null,
  );
}

/// Roles a conversation can be moved into with "Move to…"; trash and spam
/// have their own actions.
const _moveRoles = {'inbox', 'archive', 'custom'};

/// Lets the user pick a destination folder/label, limited to [accountIds]
/// when given (other accounts' copies would be skipped anyway).
Future<Mailbox?> pickMoveTarget(
  BuildContext context, {
  Set<String> accountIds = const {},
}) => showDialog<Mailbox>(
  context: context,
  builder: (_) => _MoveTargetDialog(accountIds: accountIds),
);

class _MoveTargetDialog extends ConsumerWidget {
  const _MoveTargetDialog({required this.accountIds});
  final Set<String> accountIds;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final accounts = ref.watch(accountByIdProvider);
    final async = ref.watch(mailboxesProvider);
    final multiAccount = accountIds.length != 1;
    final only = accountIds.length == 1
        ? accounts[accountIds.single]
        : accounts.length == 1
        ? accounts.values.single
        : null;
    return AlertDialog(
      title: Text(l.moveToTitle),
      contentPadding: const EdgeInsets.symmetric(vertical: 12),
      content: SizedBox(
        width: 360,
        height: 420,
        child: async.when(
          skipLoadingOnReload: true,
          loading: () => const Loading(),
          error: (e, _) => Center(child: Text(describeError(l, e))),
          data: (all) {
            final boxes =
                all
                    .where(
                      (m) =>
                          m.selectable &&
                          _moveRoles.contains(m.role) &&
                          (accountIds.isEmpty ||
                              accountIds.contains(m.accountId)),
                    )
                    .toList()
                  ..sort((a, b) {
                    final acc = a.accountId.compareTo(b.accountId);
                    if (acc != 0) return acc;
                    final ra = _moveRoles.toList().indexOf(a.role);
                    final rb = _moveRoles.toList().indexOf(b.role);
                    if (ra != rb) return ra.compareTo(rb);
                    return a.name.toLowerCase().compareTo(b.name.toLowerCase());
                  });
            if (boxes.isEmpty) return Center(child: Text(l.noMoveTargets));
            return ListView(
              children: [
                for (final m in boxes)
                  ListTile(
                    key: Key('moveTarget.${m.id}'),
                    leading: Icon(switch (m.role) {
                      'inbox' => Icons.inbox_outlined,
                      'archive' => Icons.archive_outlined,
                      _ => Icons.label_outline,
                    }),
                    title: Text(switch (m.role) {
                      'inbox' => l.folderInbox,
                      'archive' => l.folderArchive,
                      _ => m.name,
                    }),
                    subtitle: multiAccount
                        ? Text(accounts[m.accountId]?.label ?? '')
                        : null,
                    onTap: () => Navigator.of(context).pop(m),
                  ),
              ],
            );
          },
        ),
      ),
      actions: [
        if (only != null && hasFolders(only))
          TextButton(
            key: const Key('moveTarget.new'),
            onPressed: () async {
              final m = await editFolder(context, only);
              if (m != null && context.mounted) Navigator.of(context).pop(m);
            },
            child: Text(l.folderNew),
          ),
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: Text(l.cancel),
        ),
      ],
    );
  }
}
