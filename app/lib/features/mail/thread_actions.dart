import '../../core/motion/motion.dart';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../auth/session_controller.dart';
import 'mail_controllers.dart';
import 'mail_view.dart';
import '../../core/toast/toast.dart';

/// Conversation actions that make sense from [view], in toolbar order.
/// `move` is always offered last (it opens a picker).
List<ThreadOp> opsForView(MailView view) => view.isMailbox
    ? const [ThreadOp.trash, ThreadOp.spam]
    : switch (view.folder) {
        Folder.inbox => const [ThreadOp.archive, ThreadOp.trash, ThreadOp.spam],
        Folder.archive => const [ThreadOp.inbox, ThreadOp.trash, ThreadOp.spam],
        Folder.trash => const [ThreadOp.inbox],
        Folder.spam => const [ThreadOp.inbox, ThreadOp.trash],
        Folder.sent || Folder.drafts => const [ThreadOp.trash],
        null => const [ThreadOp.archive, ThreadOp.trash, ThreadOp.spam],
      };

IconData opIcon(ThreadOp op, MailView view) => switch (op) {
  ThreadOp.archive => Icons.archive_outlined,
  ThreadOp.trash => Icons.delete_outline,
  ThreadOp.spam => Icons.report_outlined,
  ThreadOp.inbox =>
    view.folder == Folder.spam
        ? Icons.report_off_outlined
        : Icons.move_to_inbox,
  ThreadOp.move => Icons.drive_file_move_outlined,
};

String opLabel(AppLocalizations l, ThreadOp op, MailView view) => switch (op) {
  ThreadOp.archive => l.actionArchive,
  ThreadOp.trash => l.actionTrash,
  ThreadOp.spam => l.actionSpam,
  ThreadOp.inbox =>
    view.folder == Folder.spam ? l.actionNotSpam : l.actionRestore,
  ThreadOp.move => l.actionMoveTo,
};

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
  return [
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
  ];
}

/// Applies [op] to [threadIds]: drops them from the current list at once,
/// closes the reading pane if it showed one of them, and reports the result
/// in a snackbar (with Undo for archive, trash and spam).
///
/// Safe to call from a widget that goes away because of the action: it reads
/// providers through the container, not the widget's `ref`.
Future<void> runThreadAction(
  BuildContext context,
  WidgetRef ref, {
  required List<String> threadIds,
  required ThreadOp op,
  Mailbox? target,
}) async {
  if (threadIds.isEmpty) return;
  final container = ProviderScope.containerOf(context, listen: false);
  final toasts = context.toasts;
  final l = context.l10n;
  final view = container.read(selectedViewProvider);
  final list = container.read(threadListProvider(view).notifier);
  final ids = threadIds.toSet();

  container.read(threadSelectionProvider.notifier).clear();
  if (ids.contains(container.read(selectedThreadProvider))) {
    container.read(selectedThreadProvider.notifier).select(null);
  }
  // Search results may still match afterwards; let the refresh decide.
  if (!view.isSearch) list.removeLocally(ids);

  // One toast for the latest action: a new one replaces it (same key).
  const key = Key('thread.action');
  void fail(Object e) => toasts.error(describeError(l, e), key: key);

  final ThreadActionResult result;
  try {
    result = await container
        .read(apiProvider)
        .threadActions(threadIds, op, mailboxId: target?.id);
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
    ThreadOp.move => l.threadsMoved(n, target?.name ?? ''),
  };
  final accounts = container.read(accountByIdProvider);
  final notes = [
    for (final s in result.skipped)
      l.actionSkipped(accounts[s.accountId]?.label ?? s.accountId, s.reason),
  ];
  if (notes.isNotEmpty || result.changed == 0) {
    // Partly or wholly skipped: what stayed is back in the list.
    await list.refresh();
  }
  final head = result.changed == 0 ? l.actionNothingChanged : done;
  final undoable =
      result.changed > 0 &&
      (op == ThreadOp.archive || op == ThreadOp.trash || op == ThreadOp.spam);
  toasts.show(
    [head, ...notes].join('\n'),
    key: key,
    tone: notes.isEmpty ? ToastTone.neutral : ToastTone.error,
    icon: switch (op) {
      ThreadOp.archive => Icons.archive_outlined,
      ThreadOp.trash => Icons.delete_outline,
      ThreadOp.spam => Icons.report_outlined,
      ThreadOp.inbox => Icons.move_to_inbox_outlined,
      ThreadOp.move => Icons.drive_file_move_outline,
    },
    action: undoable
        ? ToastAction(l.undo, key: const Key('thread.undo'), () async {
            try {
              await container
                  .read(apiProvider)
                  .threadActions(threadIds, ThreadOp.inbox);
              await list.refresh();
              toasts.show(
                l.threadsRestored(n),
                key: key,
                icon: Icons.move_to_inbox_outlined,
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
    return AlertDialog(
      title: Text(l.moveToTitle),
      contentPadding: const EdgeInsets.symmetric(vertical: 12),
      content: SizedBox(
        width: 360,
        height: 420,
        child: async.when(
          loading: () => const Center(child: LoadingIndicator()),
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
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: Text(l.cancel),
        ),
      ],
    );
  }
}
