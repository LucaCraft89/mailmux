import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/motion/motion.dart';
import '../../l10n/l10n.dart';
import 'accounts_controller.dart';

/// Up to three overlapping account colour dots: the icon of a group.
class AccountGroupDots extends StatelessWidget {
  const AccountGroupDots({super.key, required this.colors});
  final List<Color> colors;

  @override
  Widget build(BuildContext context) {
    final shown = colors.take(3).toList();
    final border = Theme.of(context).colorScheme.surface;
    return SizedBox(
      width: 24,
      height: 24,
      child: shown.isEmpty
          ? const Icon(Icons.workspaces_outlined, size: 20)
          : Stack(
              alignment: Alignment.center,
              children: [
                for (var i = 0; i < shown.length; i++)
                  Positioned(
                    left: shown.length == 1 ? 6 : i * (12 / (shown.length - 1)),
                    child: Container(
                      width: 12,
                      height: 12,
                      decoration: BoxDecoration(
                        color: shown[i],
                        shape: BoxShape.circle,
                        border: Border.all(color: border, width: 1.5),
                      ),
                    ),
                  ),
              ],
            ),
    );
  }
}

/// Creates a group, or edits [group]. Returns the saved group, or null.
Future<AccountGroup?> showAccountGroupDialog(
  BuildContext context, {
  AccountGroup? group,
}) => showDialog<AccountGroup>(
  context: context,
  builder: (_) => _GroupDialog(group: group),
);

class _GroupDialog extends ConsumerStatefulWidget {
  const _GroupDialog({this.group});
  final AccountGroup? group;

  @override
  ConsumerState<_GroupDialog> createState() => _GroupDialogState();
}

class _GroupDialogState extends ConsumerState<_GroupDialog> {
  late final _name = TextEditingController(text: widget.group?.name ?? '');
  late final Set<String> _selected = {...?widget.group?.accountIds};
  bool _saving = false;
  String? _error;

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  bool get _valid => _name.text.trim().isNotEmpty && _selected.isNotEmpty;

  Future<void> _save(List<Account> accounts) async {
    final l = context.l10n;
    final nav = Navigator.of(context);
    final ctrl = ref.read(accountGroupsProvider.notifier);
    // Keep the drawer's account order inside the group.
    final ids = [
      for (final a in accounts)
        if (_selected.contains(a.id)) a.id,
    ];
    setState(() {
      _saving = true;
      _error = null;
    });
    try {
      final name = _name.text.trim();
      final g = widget.group;
      final AccountGroup saved;
      if (g == null) {
        saved = await ctrl.create(name, ids);
      } else {
        saved = AccountGroup(id: g.id, name: name, accountIds: ids);
        await ctrl.save(saved);
      }
      nav.pop(saved);
    } on ApiException catch (e) {
      if (!mounted) return;
      setState(() {
        _saving = false;
        _error = e is ConflictException
            ? l.groupNameTaken
            : describeError(l, e);
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final accounts = ref.watch(accountsProvider).value ?? const <Account>[];
    return AlertDialog(
      title: Text(widget.group == null ? l.newGroup : l.editGroup),
      content: SizedBox(
        width: 400,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              TextField(
                key: const Key('group.name'),
                controller: _name,
                autofocus: true,
                maxLength: 64,
                decoration: InputDecoration(
                  labelText: l.groupName,
                  errorText: _error,
                ),
                onChanged: (_) => setState(() => _error = null),
                onSubmitted: (_) {
                  if (_valid && !_saving) _save(accounts);
                },
              ),
              const SizedBox(height: 8),
              Text(
                l.groupAccounts,
                style: Theme.of(context).textTheme.titleSmall,
              ),
              for (final a in accounts)
                CheckboxListTile(
                  key: Key('group.account.${a.id}'),
                  contentPadding: EdgeInsets.zero,
                  value: _selected.contains(a.id),
                  onChanged: (v) => setState(
                    () => v == true
                        ? _selected.add(a.id)
                        : _selected.remove(a.id),
                  ),
                  secondary: Icon(
                    Icons.circle,
                    size: 14,
                    color: Color(a.colorValue),
                  ),
                  title: Text(a.label, overflow: TextOverflow.ellipsis),
                  subtitle: a.label == a.email ? null : Text(a.email),
                ),
            ],
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('group.save'),
          onPressed: _valid && !_saving ? () => _save(accounts) : null,
          child: Text(l.save),
        ),
      ],
    );
  }
}

/// Groups list for the accounts screen: create, edit, reorder, delete.
class AccountGroupsSection extends ConsumerWidget {
  const AccountGroupsSection({super.key, required this.accounts});
  final List<Account> accounts;

  Future<void> _delete(
    BuildContext context,
    WidgetRef ref,
    AccountGroup g,
  ) async {
    final l = context.l10n;
    final messenger = ScaffoldMessenger.of(context);
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(l.deleteGroup),
        content: Text(l.deleteGroupConfirm(g.name)),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: Text(l.cancel),
          ),
          FilledButton(
            key: const Key('group.confirmDelete'),
            onPressed: () => Navigator.of(ctx).pop(true),
            child: Text(l.delete),
          ),
        ],
      ),
    );
    if (ok != true) return;
    try {
      await ref.read(accountGroupsProvider.notifier).delete(g.id);
    } on ApiException catch (e) {
      messenger.showSnackBar(SnackBar(content: Text(describeError(l, e))));
    }
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final groups = ref.watch(accountGroupsProvider).value ?? const [];
    final byId = {for (final a in accounts) a.id: a};
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(4, 24, 4, 4),
          child: Row(
            children: [
              Expanded(
                child: Text(
                  l.accountGroups,
                  style: Theme.of(context).textTheme.titleMedium,
                ),
              ),
              TextButton.icon(
                key: const Key('groups.new'),
                onPressed: () => showAccountGroupDialog(context),
                icon: const Icon(Icons.add),
                label: Text(l.newGroup),
              ),
            ],
          ),
        ),
        if (groups.isEmpty)
          Padding(
            padding: const EdgeInsets.all(4),
            child: Text(
              l.accountGroupsHint,
              style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                color: Theme.of(context).colorScheme.onSurfaceVariant,
              ),
            ),
          )
        else
          Card.outlined(
            clipBehavior: Clip.antiAlias,
            child: ReorderableListView(
              shrinkWrap: true,
              physics: const NeverScrollableScrollPhysics(),
              buildDefaultDragHandles: false,
              onReorderItem: (from, to) =>
                  ref.read(accountGroupsProvider.notifier).reorder(from, to),
              children: [
                for (final (i, g) in groups.indexed)
                  ListTile(
                    key: Key('group.${g.id}'),
                    leading: ReorderableDragStartListener(
                      index: i,
                      child: const Icon(Icons.drag_indicator),
                    ),
                    title: Row(
                      children: [
                        AccountGroupDots(
                          colors: [
                            for (final id in g.accountIds)
                              if (byId[id] case final a?) Color(a.colorValue),
                          ],
                        ),
                        const SizedBox(width: 8),
                        Flexible(
                          child: Text(g.name, overflow: TextOverflow.ellipsis),
                        ),
                      ],
                    ),
                    subtitle: Text(
                      [
                        for (final id in g.accountIds)
                          if (byId[id] case final a?) a.label,
                      ].join(', '),
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                    ),
                    trailing: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        MotionIconButton(
                          key: Key('group.edit.${g.id}'),
                          tooltip: l.editGroup,
                          icon: Icons.edit_outlined,
                          onPressed: () =>
                              showAccountGroupDialog(context, group: g),
                        ),
                        MotionIconButton(
                          key: Key('group.delete.${g.id}'),
                          tooltip: l.deleteGroup,
                          icon: Icons.delete_outline,
                          onPressed: () => _delete(context, ref, g),
                        ),
                      ],
                    ),
                  ),
              ],
            ),
          ),
      ],
    );
  }
}
