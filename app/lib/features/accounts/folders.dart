import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../mail/mail_controllers.dart';
import '../mail/mail_view.dart';
import '../mail/thread_actions.dart' show outlookCategoryPrefix;
import '../../core/widgets/page_column.dart';
import '../../core/widgets/loading.dart';

/// Whether folders can be made, renamed and deleted in this account.
bool hasFolders(Account a) =>
    const {'imap', 'gmail', 'jmap', 'ews', 'graph'}.contains(a.provider);

/// What the server says about a folder it could not change.
String _refusal(AppLocalizations l, ApiException e) => switch (e.message) {
  'folder_exists' => l.folderExists,
  'folder_not_empty' => l.folderNotEmpty,
  'folder_in_rule' => l.folderInRule,
  'folder_bad_name' => l.folderBadName,
  _ => e is NotFoundException ? l.featureNotOnServer : describeError(l, e),
};

/// Asks for a name and makes a folder, or renames [folder]. Returns it as it
/// is then.
Future<Mailbox?> editFolder(
  BuildContext context,
  Account account, {
  Mailbox? folder,
}) => showDialog<Mailbox>(
  context: context,
  builder: (_) => _FolderDialog(account, folder),
);

class _FolderDialog extends ConsumerStatefulWidget {
  const _FolderDialog(this.account, this.folder);
  final Account account;
  final Mailbox? folder;

  @override
  ConsumerState<_FolderDialog> createState() => _FolderDialogState();
}

class _FolderDialogState extends ConsumerState<_FolderDialog> {
  // Gmail, JMAP and Exchange name a folder with those it is in.
  late final _name = TextEditingController(
    text: widget.folder?.name.split('/').last,
  );
  String? _parent;
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    final name = _name.text.trim();
    if (name.isEmpty || _busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    final api = ref.read(apiProvider);
    try {
      final m = widget.folder == null
          ? await api.createFolder(widget.account.id, name, parentId: _parent)
          : await api.renameFolder(widget.folder!.id, name);
      ref.invalidate(mailboxesProvider);
      if (mounted) Navigator.pop(context, m);
    } on ApiException catch (e) {
      if (mounted) {
        setState(() {
          _busy = false;
          _error = _refusal(context.l10n, e);
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final parents = _ownFolders(ref, widget.account);
    return AlertDialog(
      title: Text(widget.folder == null ? l.folderNew : l.folderRename),
      scrollable: true,
      content: SizedBox(
        width: 360,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          spacing: 16,
          children: [
            TextField(
              key: const Key('folder.name'),
              controller: _name,
              autofocus: true,
              maxLength: 100,
              decoration: InputDecoration(
                labelText: l.folderName,
                errorText: _error,
                errorMaxLines: 4,
              ),
              onChanged: (_) => setState(() => _error = null),
              onSubmitted: (_) => _save(),
            ),
            if (widget.folder == null && parents.isNotEmpty)
              DropdownButtonFormField<String?>(
                key: const Key('folder.parent'),
                isExpanded: true,
                initialValue: _parent,
                decoration: InputDecoration(labelText: l.folderInside),
                items: [
                  DropdownMenuItem(child: Text(l.folderTop)),
                  for (final m in parents)
                    DropdownMenuItem(
                      value: m.id,
                      child: Text(m.name, overflow: TextOverflow.ellipsis),
                    ),
                ],
                onChanged: _busy ? null : (v) => _parent = v,
              ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('folder.save'),
          onPressed: _busy || _name.text.trim().isEmpty ? null : _save,
          child: Text(l.save),
        ),
      ],
    );
  }
}

List<Mailbox> _ownFolders(WidgetRef ref, Account a) => [
  for (final m in ref.watch(mailboxesProvider).value ?? const <Mailbox>[])
    if (m.accountId == a.id &&
        m.role == 'custom' &&
        !m.remoteId.startsWith(outlookCategoryPrefix))
      m,
];

/// The user's own folders of an account, to make, rename or delete.
class FoldersScreen extends ConsumerWidget {
  const FoldersScreen(this.account, {super.key});
  final Account account;

  Future<void> _delete(BuildContext context, WidgetRef ref, Mailbox m) async {
    final l = context.l10n;
    final toasts = context.toasts;
    final ok = await showDialog<bool>(
      context: context,
      builder: (c) => AlertDialog(
        title: Text(l.folderDeleteTitle(m.name)),
        content: Text(
          account.provider == 'gmail'
              ? l.folderDeleteBodyLabel
              : l.folderDeleteBody,
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(c, false),
            child: Text(l.cancel),
          ),
          FilledButton(
            key: const Key('folder.delete.confirm'),
            onPressed: () => Navigator.pop(c, true),
            child: Text(l.delete),
          ),
        ],
      ),
    );
    if (ok != true || !context.mounted) return;
    try {
      await ref.read(apiProvider).deleteFolder(m.id);
    } on ApiException catch (e) {
      toasts.error(_refusal(l, e));
      return;
    }
    if (!context.mounted) return;
    if (ref.read(selectedViewProvider).mailboxId == m.id) {
      ref.read(selectedViewProvider.notifier).selectFolder(Folder.inbox);
    }
    ref.invalidate(mailboxesProvider);
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final own = _ownFolders(ref, account);
    return Scaffold(
      appBar: AppBar(title: Text(l.folders)),
      floatingActionButton: FloatingActionButton.extended(
        key: const Key('folders.new'),
        onPressed: () => editFolder(context, account),
        icon: const Icon(Icons.create_new_folder_outlined),
        label: Text(l.folderNew),
      ),
      body: ref
          .watch(mailboxesProvider)
          .when(
            skipLoadingOnReload: true,
            skipLoadingOnRefresh: true,
            loading: () => const Loading(),
            error: (e, _) => Center(child: Text(describeError(l, e))),
            data: (_) => PageColumn(
              maxWidth: 760,
              child: ListView(
                padding: const EdgeInsets.fromLTRB(16, 16, 16, 96),
                children: [
                  Text(
                    '${account.email}\n${l.folderIntro}',
                    style: Theme.of(context).textTheme.bodyMedium
                        ?.copyWith(color: cs.onSurfaceVariant),
                  ),
                  const SizedBox(height: 16),
                  if (own.isEmpty)
                    Padding(
                      padding: const EdgeInsets.all(24),
                      child: Center(child: Text(l.folderNone)),
                    )
                  else
                    Card.outlined(
                      clipBehavior: Clip.antiAlias,
                      child: Column(
                        children: [
                          for (final m in own)
                            ListTile(
                              key: Key('folders.row.${m.id}'),
                              leading: const Icon(Icons.folder_outlined),
                              title: Text(m.name),
                              onTap: () =>
                                  editFolder(context, account, folder: m),
                              trailing: IconButton(
                                key: Key('folders.delete.${m.id}'),
                                tooltip: l.delete,
                                icon: const Icon(Icons.delete_outline),
                                onPressed: () => _delete(context, ref, m),
                              ),
                            ),
                        ],
                      ),
                    ),
                ],
              ),
            ),
          ),
    );
  }
}
