import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_client.dart';
import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import 'mail_controllers.dart';

const mergeIcon = Icons.merge;
const splitIcon = Icons.call_split;

/// Joins [threadIds] into one conversation, with Undo.
Future<void> mergeConversations(
  BuildContext context,
  WidgetRef ref,
  List<String> threadIds,
) => _arrange(
  context,
  (api) => api.mergeThreads(threadIds),
  threadIds: threadIds,
  done: context.l10n.threadsMerged(threadIds.length),
  icon: mergeIcon,
);

/// Takes [message] and the replies to it out of [threadId], with Undo.
Future<void> splitConversation(
  BuildContext context,
  WidgetRef ref, {
  required String threadId,
  required String messageId,
}) => _arrange(
  context,
  (api) => api.splitThread(messageId),
  threadIds: [threadId],
  done: context.l10n.threadSplit,
  icon: splitIcon,
);

Future<void> _arrange(
  BuildContext context,
  Future<Arranged> Function(MailmuxApi) change, {
  required List<String> threadIds,
  required String done,
  required IconData icon,
}) async {
  final container = ProviderScope.containerOf(context, listen: false);
  final toasts = context.toasts;
  final l = context.l10n;
  final view = container.read(selectedViewProvider);
  final list = container.read(threadListProvider(view).notifier);
  final api = container.read(apiProvider);
  const key = Key('thread.action');

  // The conversation in the reading pane may be one that is no more.
  Future<void> refresh(String? now) async {
    final open = container.read(selectedThreadProvider);
    if (threadIds.length > 1 && now != null && threadIds.contains(open)) {
      container.read(selectedThreadProvider.notifier).select(now);
    }
    for (final id in {...threadIds, ?now}) {
      container.invalidate(threadMessagesProvider(id));
    }
    await list.refresh();
  }

  container.read(threadSelectionProvider.notifier).clear();
  final Arranged result;
  try {
    result = await change(api);
  } on ApiException catch (e) {
    if (e is UnauthorizedException) {
      await container.read(sessionProvider.notifier).expire();
      return;
    }
    toasts.error(describeError(l, e), key: key);
    return;
  }
  await refresh(result.threadId);
  toasts.show(
    done,
    key: key,
    icon: icon,
    action: ToastAction(l.undo, key: const Key('thread.undo'), () async {
      try {
        await api.arrangeThreads(result.undo);
        // Split off and opened since: it is part of the other one again.
        if (threadIds.length == 1 &&
            container.read(selectedThreadProvider) == result.threadId) {
          container.read(selectedThreadProvider.notifier).select(threadIds[0]);
        }
        await refresh(null);
      } on ApiException catch (e) {
        toasts.error(describeError(l, e), key: key);
      }
    }),
  );
}
