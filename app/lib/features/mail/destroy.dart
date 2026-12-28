import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../core/api/api_error.dart';
import '../../core/motion/motion.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../auth/session_controller.dart';
import 'mail_controllers.dart';
import 'mail_view.dart';
import 'thread_actions.dart';

/// Mailmux can delete for good in these; Gmail empties Trash and Spam by
/// itself.
bool _able(Account? a) =>
    const {'imap', 'pop3', 'jmap', 'ews', 'graph'}.contains(a?.provider);

/// Whether [view] is Trash or Spam and shows an account that can be emptied.
final canEmptyProvider = Provider.autoDispose.family<bool, MailView>((
  ref,
  view,
) {
  if (view.isSearch || view.isLabel || view.isMailbox) return false;
  if (view.folder != Folder.trash && view.folder != Folder.spam) return false;
  final members = view.groupId == null
      ? null
      : ref.watch(accountGroupByIdProvider)[view.groupId]?.members;
  return (ref.watch(accountsProvider).value ?? const <Account>[]).any(
    (a) =>
        _able(a) &&
        (view.accountId == null || a.id == view.accountId) &&
        (members?.contains(a.id) ?? true),
  );
});

Future<bool> _confirm(BuildContext context, String title) async {
  final l = context.l10n;
  final cs = Theme.of(context).colorScheme;
  return await showDialog<bool>(
        context: context,
        builder: (ctx) => AlertDialog(
          title: Text(title),
          content: Text(l.destroyWarning),
          actions: [
            TextButton(
              onPressed: () => Navigator.of(ctx).pop(false),
              child: Text(l.cancel),
            ),
            FilledButton(
              key: const Key('destroy.confirm'),
              style: FilledButton.styleFrom(
                backgroundColor: cs.error,
                foregroundColor: cs.onError,
              ),
              onPressed: () => Navigator.of(ctx).pop(true),
              child: Text(l.actionDestroy),
            ),
          ],
        ),
      ) ??
      false;
}

/// "Delete for good" for conversations in Trash.
List<Widget> destroyButtons(
  BuildContext context,
  WidgetRef ref, {
  required MailView view,
  required List<String> threadIds,
  required Set<String> accountIds,
  required String keyPrefix,
  VoidCallback? onDone,
}) {
  final accounts = ref.watch(accountByIdProvider);
  if (view.folder != Folder.trash ||
      !accountIds.any((id) => _able(accounts[id]))) {
    return const [];
  }
  final l = context.l10n;
  return [
    MotionIconButton(
      key: Key('$keyPrefix.destroy'),
      tooltip: l.actionDestroy,
      icon: Icons.delete_forever_outlined,
      onPressed: () async {
        final ok = await _confirm(context, l.destroyTitle(threadIds.length));
        if (!ok || !context.mounted) return;
        await runThreadAction(
          context,
          ref,
          threadIds: threadIds,
          op: ThreadOp.destroy,
        );
        onDone?.call();
      },
    ),
  ];
}

/// First row of Trash and Spam: delete all of it for good.
class EmptyFolderRow extends ConsumerStatefulWidget {
  const EmptyFolderRow({super.key, required this.view});
  final MailView view;

  @override
  ConsumerState<EmptyFolderRow> createState() => _EmptyFolderRowState();
}

class _EmptyFolderRowState extends ConsumerState<EmptyFolderRow> {
  bool _busy = false;

  Future<void> _run() async {
    final l = context.l10n;
    final toasts = context.toasts;
    final view = widget.view;
    final trash = view.folder == Folder.trash;
    if (!await _confirm(context, trash ? l.emptyTrashAsk : l.emptySpamAsk)) {
      return;
    }
    if (!mounted) return;
    setState(() => _busy = true);
    final container = ProviderScope.containerOf(context, listen: false);
    container.read(selectedThreadProvider.notifier).select(null);
    container.read(threadSelectionProvider.notifier).clear();
    const key = Key('thread.action');
    try {
      final r = await container
          .read(apiProvider)
          .emptyMailbox(
            trash ? 'trash' : 'spam',
            accountId: view.accountId,
            address: view.address,
            groupId: view.groupId,
          );
      final accounts = container.read(accountByIdProvider);
      toasts.show(
        [
          r.changed == 0
              ? l.actionNothingChanged
              : trash
              ? l.trashEmptied
              : l.spamEmptied,
          for (final s in r.skipped)
            l.actionSkipped(
              accounts[s.accountId]?.label ?? s.accountId,
              s.reason,
            ),
        ].join('\n'),
        key: key,
        icon: Icons.delete_forever_outlined,
      );
    } on ApiException catch (e) {
      toasts.error(describeError(l, e), key: key);
    } finally {
      if (mounted) setState(() => _busy = false);
      await container.read(threadListProvider(view).notifier).refresh();
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    return Align(
      alignment: AlignmentDirectional.centerEnd,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 4),
        child: TextButton.icon(
          key: const Key('folder.empty'),
          onPressed: _busy ? null : _run,
          icon: const Icon(Icons.delete_forever_outlined),
          label: Text(
            widget.view.folder == Folder.trash ? l.emptyTrash : l.emptySpam,
          ),
        ),
      ),
    );
  }
}
