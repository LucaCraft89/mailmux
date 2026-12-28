import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/motion/motion.dart';
import '../../l10n/l10n.dart';
import 'address_marks.dart';
import 'accounts_controller.dart';
import '../../core/toast/toast.dart';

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

/// What is in a group, in a line.
String groupMembers(AccountGroup g, Map<String, Account> accounts) => [
  for (final id in g.accountIds) ?accounts[id]?.label,
  for (final a in g.addresses)
    if (accounts.containsKey(a.accountId)) a.address,
].join(', ');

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

  /// Whole accounts, and single addresses of the others.
  late final Set<String> _selected = {...?widget.group?.accountIds};
  late final Set<GroupAddress> _addresses = {...?widget.group?.addresses};

  /// Accounts whose addresses are shown, when the user opened or closed them.
  final _open = <String, bool>{};
  bool _saving = false;
  String? _error;

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  bool get _valid =>
      _name.text.trim().isNotEmpty &&
      (_selected.isNotEmpty || _addresses.isNotEmpty);

  static List<GroupAddress> _all(Account a) => [
    for (final e in [a.email.toLowerCase(), ...a.aliases])
      (accountId: a.id, address: e),
  ];

  void _pickAccount(Account a, bool on) => setState(() {
    _addresses.removeAll(_all(a));
    on ? _selected.add(a.id) : _selected.remove(a.id);
  });

  void _pickAddress(Account a, GroupAddress address, bool on) => setState(() {
    final all = _all(a);
    if (_selected.remove(a.id)) _addresses.addAll(all);
    on ? _addresses.add(address) : _addresses.remove(address);
    // All of them: the account, with addresses it gets later.
    if (_addresses.containsAll(all)) _pickAccount(a, true);
  });

  Future<void> _save(List<Account> accounts) async {
    final l = context.l10n;
    final nav = Navigator.of(context);
    final ctrl = ref.read(accountGroupsProvider.notifier);
    // Keep the drawer's account order inside the group.
    final ids = [
      for (final a in accounts)
        if (_selected.contains(a.id)) a.id,
    ];
    final addresses = [
      for (final a in accounts)
        if (!_selected.contains(a.id)) ..._all(a).where(_addresses.contains),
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
        saved = await ctrl.create(name, ids, addresses);
      } else {
        saved = AccountGroup(
          id: g.id,
          name: name,
          accountIds: ids,
          addresses: addresses,
        );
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

  List<Widget> _account(AppLocalizations l, Account a) {
    final cs = Theme.of(context).colorScheme;
    final all = _all(a);
    final whole = _selected.contains(a.id);
    final some = all.any(_addresses.contains);
    final several = all.length > 1;
    final open = several && (_open[a.id] ?? (some || all.length <= 6));
    return [
      Row(
        children: [
          Expanded(
            child: CheckboxListTile(
              key: Key('group.account.${a.id}'),
              contentPadding: EdgeInsets.zero,
              controlAffinity: ListTileControlAffinity.leading,
              tristate: some,
              value: whole ? true : (some ? null : false),
              onChanged: (_) => _pickAccount(a, !whole),
              title: Row(
                children: [
                  Flexible(
                    child: Text(a.label, overflow: TextOverflow.ellipsis),
                  ),
                  const SizedBox(width: 8),
                  Icon(
                    Icons.circle,
                    size: 12,
                    color: ref.watch(addressColorsProvider).of(a),
                  ),
                ],
              ),
              subtitle: several
                  ? Text(l.groupAddressCount(all.length))
                  : a.label == a.email
                  ? null
                  : Text(a.email, overflow: TextOverflow.ellipsis),
            ),
          ),
          if (several)
            MotionIconButton(
              key: Key('group.open.${a.id}'),
              tooltip: open ? l.groupHideAddresses : l.groupShowAddresses,
              icon: open ? Icons.expand_less : Icons.expand_more,
              onPressed: () => setState(() => _open[a.id] = !open),
            ),
        ],
      ),
      if (open) ...[
        for (final x in all)
          CheckboxListTile(
            key: Key('group.address.${x.address}'),
            contentPadding: const EdgeInsetsDirectional.only(start: 32),
            controlAffinity: ListTileControlAffinity.leading,
            dense: true,
            value: whole || _addresses.contains(x),
            onChanged: (v) => _pickAddress(a, x, v == true),
            title: Text(x.address, overflow: TextOverflow.ellipsis),
          ),
        if (!whole && _addresses.contains(all.first))
          Padding(
            padding: const EdgeInsetsDirectional.only(start: 40, bottom: 8),
            child: Text(
              l.groupMainHint(a.email),
              style: Theme.of(context).textTheme.bodySmall
                  ?.copyWith(color: cs.onSurfaceVariant),
            ),
          ),
      ],
    ];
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
              for (final a in accounts) ..._account(l, a),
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
    final toasts = context.toasts;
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
      toasts.error(describeError(l, e));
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
                            for (final id in g.members)
                              if (byId[id] case final a?)
                                ref.watch(addressColorsProvider).of(a),
                          ],
                        ),
                        const SizedBox(width: 8),
                        Flexible(
                          child: Text(g.name, overflow: TextOverflow.ellipsis),
                        ),
                      ],
                    ),
                    subtitle: Text(
                      groupMembers(g, byId),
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
