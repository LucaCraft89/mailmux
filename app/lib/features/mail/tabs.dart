import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../live/live_events.dart';
import 'inbox_tabs.dart';
import 'after_action.dart';
import 'mail_controllers.dart';

/// Own tabs and senders with a fixed tab. Null on servers without them.
final tabsProvider = FutureProvider.autoDispose<MailTabs?>((ref) async {
  ref.watch(liveEventsProvider.select((s) => s.revision));
  try {
    return await ref.watch(apiProvider).tabs();
  } on NotFoundException {
    return null;
  }
});

/// The user's own tabs, as far as known.
final ownTabsProvider = Provider.autoDispose<List<MailTab>>(
  (ref) => ref.watch(tabsProvider).value?.tabs ?? const [],
);

/// Mail can be put in another tab: there are tabs, and the server knows how.
final canMoveToTabProvider = Provider.autoDispose<bool>(
  (ref) =>
      ref.watch(inboxTabsProvider) && ref.watch(tabsProvider).value != null,
);

/// Asks for the name of a tab. Null: given up.
Future<String?> askTabName(BuildContext context, {String name = ''}) =>
    showDialog<String>(
      context: context,
      builder: (_) => _NameDialog(name: name),
    );

/// Asks for a name and makes a tab.
Future<MailTab?> newTab(BuildContext context, WidgetRef ref) async {
  final l = context.l10n;
  final toasts = context.toasts;
  final api = ref.read(apiProvider);
  final name = await askTabName(context);
  if (name == null) return null;
  try {
    final tab = await api.createTab(name);
    if (context.mounted) ref.invalidate(tabsProvider);
    return tab;
  } on ConflictException {
    toasts.error(l.tabNameTaken);
  } on ApiException catch (e) {
    toasts.error(describeError(l, e));
  }
  return null;
}

/// Shows [threadIds] in the tab [to], or asks for one. Returns whether they left the
/// tab in view.
Future<bool> moveToTab(
  BuildContext context,
  WidgetRef ref, {
  required List<String> threadIds,
  ({String tab, String name})? to,
}) async {
  if (threadIds.isEmpty) return false;
  final container = ProviderScope.containerOf(context, listen: false);
  final view = container.read(selectedViewProvider);
  final from = view.category ?? 'primary';
  final l = context.l10n;
  final toasts = context.toasts;
  final pick = to != null
      ? (tab: to.tab, name: to.name, senders: false)
      : await showDialog<({String tab, String name, bool senders})>(
          context: context,
          builder: (_) => _TabPicker(current: from),
        );
  if (pick == null) return false;
  final api = container.read(apiProvider);
  final list = container.read(threadListProvider(view).notifier);
  final ids = threadIds.toSet();
  final leaves = pick.tab != from;
  container.read(threadSelectionProvider.notifier).clear();
  if (leaves) {
    leaveThreads(container, ids);
    list.removeLocally(ids);
  }
  const key = Key('thread.action');
  try {
    await api.moveToTab(threadIds, pick.tab, senders: pick.senders);
  } on ApiException catch (e) {
    toasts.error(describeError(l, e), key: key);
    await list.refresh();
    return false;
  }
  toasts.show(
    l.movedToTab(pick.name),
    key: key,
    action: ToastAction(l.undo, key: const Key('thread.undo'), () async {
      try {
        // An own tab holds only what was put there; the others sort by
        // themselves.
        await api.moveToTab(threadIds, null, senders: pick.senders);
        if (!inboxCategories.contains(from)) {
          await api.moveToTab(threadIds, from);
        }
        await list.refresh();
      } on ApiException catch (e) {
        toasts.error(describeError(l, e), key: key);
      }
    }),
  );
  return leaves;
}

class _TabPicker extends ConsumerStatefulWidget {
  const _TabPicker({required this.current});
  final String current;

  @override
  ConsumerState<_TabPicker> createState() => _TabPickerState();
}

class _TabPickerState extends ConsumerState<_TabPicker> {
  bool _senders = false;

  void _pick(String tab, String name) =>
      Navigator.pop(context, (tab: tab, name: name, senders: _senders));

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final own = ref.watch(ownTabsProvider);
    Widget row(String tab, String name) => ListTile(
      key: Key('tab.pick.$tab'),
      leading: Icon(categoryIcon(tab)),
      title: Text(name, overflow: TextOverflow.ellipsis),
      trailing: tab == widget.current ? const Icon(Icons.check) : null,
      onTap: () => _pick(tab, name),
    );
    return AlertDialog(
      title: Text(l.actionMoveToTab),
      contentPadding: const EdgeInsets.fromLTRB(8, 16, 8, 0),
      content: SizedBox(
        width: 360,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Flexible(
              child: ListView(
                shrinkWrap: true,
                children: [
                  for (final t in tabOrder(own)) row(t, tabName(l, t, own)),
                  ListTile(
                    key: const Key('tab.pick.new'),
                    leading: const Icon(Icons.add),
                    title: Text(l.tabNew),
                    onTap: () async {
                      final t = await newTab(context, ref);
                      if (t != null && mounted) _pick(t.id, t.name);
                    },
                  ),
                ],
              ),
            ),
            const Divider(height: 1),
            CheckboxListTile(
              key: const Key('tab.senders'),
              value: _senders,
              controlAffinity: ListTileControlAffinity.leading,
              title: Text(l.tabAllFromSender),
              subtitle: Text(l.tabAllFromSenderHint),
              onChanged: (v) => setState(() => _senders = v ?? false),
            ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: Text(l.cancel),
        ),
      ],
    );
  }
}

class _NameDialog extends StatefulWidget {
  const _NameDialog({required this.name});
  final String name;

  @override
  State<_NameDialog> createState() => _NameDialogState();
}

class _NameDialogState extends State<_NameDialog> {
  late final _name = TextEditingController(text: widget.name);

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  void _done() {
    final n = _name.text.trim();
    if (n.isNotEmpty) Navigator.pop(context, n);
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    return AlertDialog(
      scrollable: true,
      title: Text(widget.name.isEmpty ? l.tabNew : l.tabRename),
      content: TextField(
        key: const Key('tab.name'),
        controller: _name,
        autofocus: true,
        maxLength: 40,
        decoration: InputDecoration(labelText: l.tabName),
        onSubmitted: (_) => _done(),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('tab.name.ok'),
          onPressed: _done,
          child: Text(l.save),
        ),
      ],
    );
  }
}
