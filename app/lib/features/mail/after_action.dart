import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/api/models.dart';
import '../../core/prefs/ui_prefs.dart';
import 'mail_controllers.dart';

/// What opens when the open conversation leaves the list: archived, deleted,
/// snoozed, moved.
enum AfterAction { list, next, previous }

/// Synced (`reading.after`).
final afterActionProvider =
    NotifierProvider<AfterActionController, AfterAction>(
      AfterActionController.new,
    );

class AfterActionController extends Notifier<AfterAction> {
  static const _path = ['reading', 'after'];

  @override
  AfterAction build() {
    final v = ref.watch(uiPrefsProvider.select((p) => p.at(_path)));
    return AfterAction.values.firstWhere(
      (a) => a.name == v,
      orElse: () => AfterAction.list,
    );
  }

  Future<void> set(AfterAction a) async {
    state = a;
    await ref
        .read(uiPrefsProvider.notifier)
        .set(_path, a == AfterAction.list ? null : a.name);
  }
}

/// The conversation of [items] to go to when [ids] leave; null is the list.
ThreadSummary? neighbourOf(
  List<ThreadSummary> items,
  Set<String> ids,
  AfterAction after,
) {
  if (after == AfterAction.list) return null;
  final seen = after == AfterAction.next ? items : items.reversed.toList();
  final last = seen.lastIndexWhere((t) => ids.contains(t.id));
  return last < 0 ? null : seen.skip(last + 1).firstOrNull;
}

/// [neighbourOf] in the list on screen, as the user chose.
ThreadSummary? neighbourIn(ProviderContainer container, Set<String> ids) =>
    neighbourOf(
      container
          .read(threadListProvider(container.read(selectedViewProvider)))
          .items,
      ids,
      container.read(afterActionProvider),
    );

/// Call before [ids] are taken out of the list: if the reading pane shows
/// one of them, it goes on to what the user chose.
void leaveThreads(ProviderContainer container, Set<String> ids) {
  if (!ids.contains(container.read(selectedThreadProvider))) return;
  container
      .read(selectedThreadProvider.notifier)
      .select(neighbourIn(container, ids)?.id);
}
