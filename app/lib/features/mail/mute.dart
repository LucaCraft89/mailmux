import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import 'mail_controllers.dart';
import 'mail_view.dart';

IconData muteIcon(bool mute) =>
    mute ? Icons.volume_off_outlined : Icons.volume_up_outlined;

/// Mutes [threadIds] (they leave the inbox, and so does new mail in them) or
/// unmutes them, and offers Undo.
Future<void> runMute(
  BuildContext context,
  WidgetRef ref, {
  required List<String> threadIds,
  required bool mute,
}) async {
  if (threadIds.isEmpty) return;
  final container = ProviderScope.containerOf(context, listen: false);
  final toasts = context.toasts;
  final l = context.l10n;
  final view = container.read(selectedViewProvider);
  final list = container.read(threadListProvider(view).notifier);
  final api = container.read(apiProvider);
  final ids = threadIds.toSet();
  final hides = mute && view.folder == Folder.inbox;

  container.read(threadSelectionProvider.notifier).clear();
  if (hides) {
    if (ids.contains(container.read(selectedThreadProvider))) {
      container.read(selectedThreadProvider.notifier).select(null);
    }
    list.removeLocally(ids);
  }

  void refreshOpen() {
    for (final id in threadIds) {
      container.invalidate(threadMessagesProvider(id));
    }
  }

  const key = Key('thread.action');
  final List<String> archived;
  try {
    archived =
        await api.muteThreads(threadIds, mute) ??
        (hides ? threadIds : const []);
  } on ApiException catch (e) {
    if (e is UnauthorizedException) {
      await container.read(sessionProvider.notifier).expire();
      return;
    }
    await list.refresh();
    toasts.error(describeError(l, e), key: key);
    return;
  }
  if (!hides) await list.refresh();
  refreshOpen();
  final n = threadIds.length;
  toasts.show(
    mute ? l.threadsMuted(n) : l.threadsUnmuted(n),
    key: key,
    icon: muteIcon(mute),
    action: ToastAction(l.undo, key: const Key('thread.undo'), () async {
      try {
        await api.muteThreads(threadIds, !mute);
        if (archived.isNotEmpty) {
          await api.threadActions(archived, ThreadOp.inbox);
        }
        await list.refresh();
        refreshOpen();
      } on ApiException catch (e) {
        toasts.error(describeError(l, e), key: key);
      }
    }),
  );
}
