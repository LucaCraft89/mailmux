import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/files/file_saver.dart';
import '../../core/toast/toast.dart';
import '../../core/widgets/sender_avatar.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../../core/util/emails.dart';
import '../compose/body_editor.dart' show filePickerProvider;
import '../compose/recipient_field.dart';
import '../../core/widgets/page_column.dart';
import 'carddav_screen.dart';
import 'duplicates_screen.dart';
import '../../core/widgets/loading.dart';

/// Rows fetched per search; enough for most books, and search narrows it.
const contactsPage = 300;

typedef ContactQuery = ({String q, bool saved, bool written});

final contactGroupsProvider = FutureProvider.autoDispose<List<ContactGroup>>(
  (ref) => ref.watch(apiProvider).contactGroups(),
);

final contactBookProvider = FutureProvider.autoDispose
    .family<List<Contact>, ContactQuery>(
      (ref, k) => ref
          .watch(apiProvider)
          .contactBook(
            q: k.q,
            saved: k.saved,
            written: k.written,
            limit: contactsPage,
          ),
    );

final contactsSaverProvider =
    Provider<Future<String?> Function(String name, Uint8List bytes)>(
      (ref) => saveBytes,
    );

/// Asks for a name and saves [email] to the address book. With [existing]
/// it edits that contact's name.
Future<void> editContact(
  BuildContext context,
  WidgetRef ref, {
  String email = '',
  String name = '',
  bool existing = false,
  List<String> others = const [],
}) async {
  final l = context.l10n;
  final r = await showDialog<_ContactEdit>(
    context: context,
    builder: (_) => _ContactDialog(
      email: email,
      name: name,
      existing: existing,
      others: others,
    ),
  );
  if (r == null || !context.mounted) return;
  final toasts = context.toasts;
  try {
    await ref.read(apiProvider).saveContact(r.email, r.name, others: r.others);
    toasts.show(l.contactSaved(r.email));
    if (context.mounted) refreshContacts(ref);
  } on ApiException catch (e) {
    toasts.error(describeError(l, e));
  }
}

/// Settings › Contacts: the address book.
class ContactsScreen extends ConsumerStatefulWidget {
  const ContactsScreen({super.key});

  @override
  ConsumerState<ContactsScreen> createState() => _ContactsScreenState();
}

class _ContactsScreenState extends ConsumerState<ContactsScreen> {
  final _search = TextEditingController();
  Timer? _debounce;
  String _q = '';

  /// 0 everyone, 1 saved, 2 groups, 3 written to.
  int _view = 0;
  bool get _saved => _view == 1;
  bool get _groups => _view == 2;

  @override
  void dispose() {
    _debounce?.cancel();
    _search.dispose();
    super.dispose();
  }

  void _onSearch(String v) {
    _debounce?.cancel();
    _debounce = Timer(const Duration(milliseconds: 250), () {
      if (mounted) setState(() => _q = v.trim());
    });
  }

  Future<void> _remove(Contact c) async {
    final l = context.l10n;
    final toasts = context.toasts;
    final api = ref.read(apiProvider);
    // The offer to undo may outlive this screen.
    Future<void> bringBack() async {
      try {
        await api.saveContact(
          c.email,
          c.name,
          others: c.others,
          saved: c.saved,
        );
        if (mounted) refreshContacts(ref);
      } on ApiException catch (e) {
        toasts.error(describeError(l, e));
      }
    }

    try {
      await api.hideContact(c.email);
      if (mounted) refreshContacts(ref);
      toasts.show(
        l.contactRemoved(c.email),
        action: ToastAction(l.undo, () => unawaited(bringBack())),
      );
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
  }

  Future<void> _import() async {
    final l = context.l10n;
    final toasts = context.toasts;
    final files = await ref.read(filePickerProvider)(images: false);
    if (files.isEmpty) return;
    final file = files.first.bytes;
    String? text;
    try {
      text = utf8.decode(file);
      // UTF-16.
      if (text.contains('\x00')) text = null;
    } on FormatException {
      // An old program's export: the server finds out what it is.
    }
    if (text != null && !text.toUpperCase().contains('BEGIN:VCARD')) {
      toasts.error(l.contactsImportNotVcard);
      return;
    }
    try {
      final n = await ref
          .read(apiProvider)
          .importVcard(text: text, file: text == null ? file : null);
      toasts.show(l.contactsImported(n));
      if (mounted) refreshContacts(ref);
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
  }

  /// Saves the list on screen as a file; with the groups, everyone.
  Future<void> _export() async {
    final l = context.l10n;
    final toasts = context.toasts;
    final save = ref.read(contactsSaverProvider);
    try {
      final file = await ref
          .read(apiProvider)
          .exportVcard(saved: _saved, written: _view == 3);
      if (file.isEmpty) {
        toasts.show(l.contactsExportEmpty);
        return;
      }
      final path = await save('contacts.vcf', file);
      toasts.show(path == null ? l.downloadStarted : l.savedTo(path));
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    } catch (_) {
      toasts.error(l.errorUnexpected);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final async = _groups
        ? const AsyncValue<List<Contact>>.data([])
        : ref.watch(
            contactBookProvider((q: _q, saved: _saved, written: _view == 3)),
          );
    final same = _groups || _q.isNotEmpty
        ? 0
        : ref.watch(contactDuplicatesProvider).value?.length ?? 0;
    return Scaffold(
      appBar: AppBar(
        title: Text(l.contactsTitle),
        actions: [
          IconButton(
            key: const Key('contacts.carddav'),
            tooltip: l.cardDavTitle,
            icon: const Icon(Icons.cloud_sync_outlined),
            onPressed: () => Navigator.of(context).push(
              MaterialPageRoute<void>(builder: (_) => const CardDavScreen()),
            ),
          ),
          IconButton(
            key: const Key('contacts.import'),
            tooltip: l.contactsImport,
            icon: const Icon(Icons.upload_file),
            onPressed: _import,
          ),
          IconButton(
            key: const Key('contacts.export'),
            tooltip: l.contactsExport,
            icon: const Icon(Icons.download),
            onPressed: _export,
          ),
        ],
      ),
      floatingActionButton: _groups
          ? FloatingActionButton.extended(
              key: const Key('groups.add'),
              onPressed: () => editGroup(context, ref),
              icon: const Icon(Icons.group_add_outlined),
              label: Text(l.cgroupAdd),
            )
          : FloatingActionButton.extended(
              key: const Key('contacts.add'),
              onPressed: () => editContact(context, ref),
              icon: const Icon(Icons.person_add_alt),
              label: Text(l.contactAdd),
            ),
      body: PageColumn(
        maxWidth: 640,
        child: Column(
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 12, 16, 4),
              child: TextField(
                key: const Key('contacts.search'),
                controller: _search,
                onChanged: _onSearch,
                decoration: InputDecoration(
                  prefixIcon: const Icon(Icons.search),
                  hintText: l.contactsSearch,
                  border: const OutlineInputBorder(),
                  isDense: true,
                ),
              ),
            ),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 4),
              child: SizedBox(
                width: double.infinity,
                child: SegmentedButton<int>(
                  key: const Key('contacts.filter'),
                  showSelectedIcon: false,
                  // Four labels on a phone.
                  style: SegmentedButton.styleFrom(
                    padding: const EdgeInsets.symmetric(horizontal: 4),
                  ),
                  segments: [
                    ButtonSegment(value: 0, label: Text(l.contactsAll)),
                    ButtonSegment(value: 3, label: Text(l.contactsWritten)),
                    ButtonSegment(value: 1, label: Text(l.contactsSaved)),
                    ButtonSegment(value: 2, label: Text(l.contactGroups)),
                  ],
                  selected: {_view},
                  onSelectionChanged: (s) => setState(() => _view = s.first),
                ),
              ),
            ),
            if (same > 0)
              ListTile(
                key: const Key('contacts.duplicates'),
                leading: const Icon(Icons.merge),
                title: Text(l.duplicatesFound(same)),
                trailing: const Icon(Icons.chevron_right),
                onTap: () => Navigator.of(context).push(
                  MaterialPageRoute<void>(
                    builder: (_) => const DuplicatesScreen(),
                  ),
                ),
              ),
            if (_groups)
              Expanded(child: _GroupList(query: _q))
            else
              Expanded(
                child: async.when(
                  loading: () => const Loading(),
                  error: (e, _) => Center(child: Text(describeError(l, e))),
                  data: (list) {
                    if (list.isEmpty) {
                      return Center(
                        child: Padding(
                          padding: const EdgeInsets.all(24),
                          child: Text(
                            _q.isNotEmpty ? l.contactsNoMatch : l.contactsEmpty,
                            textAlign: TextAlign.center,
                            style: t.textTheme.bodyMedium,
                          ),
                        ),
                      );
                    }
                    return ListView.builder(
                      padding: const EdgeInsets.only(bottom: 96),
                      itemCount:
                          list.length + (list.length >= contactsPage ? 1 : 0),
                      itemBuilder: (context, i) {
                        if (i == list.length) {
                          return Padding(
                            padding: const EdgeInsets.all(16),
                            child: Text(
                              l.contactsMore(contactsPage),
                              textAlign: TextAlign.center,
                              style: t.textTheme.bodySmall,
                            ),
                          );
                        }
                        return _ContactTile(
                          contact: list[i],
                          onEdit: () => editContact(
                            context,
                            ref,
                            email: list[i].email,
                            name: list[i].name,
                            existing: true,
                            others: list[i].others,
                          ),
                          onRemove: () => _remove(list[i]),
                        );
                      },
                    );
                  },
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _ContactTile extends StatelessWidget {
  const _ContactTile({
    required this.contact,
    required this.onEdit,
    required this.onRemove,
  });
  final Contact contact;
  final VoidCallback onEdit;
  final VoidCallback onRemove;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final c = contact;
    final hasName = c.name.isNotEmpty;
    return ListTile(
      key: Key('contacts.row.${c.email}'),
      leading: SenderAvatar(address: c.email, name: c.name),
      title: Row(
        children: [
          Flexible(
            child: Text(
              hasName ? c.name : c.email,
              overflow: TextOverflow.ellipsis,
            ),
          ),
          if (c.saved) ...[
            const SizedBox(width: 6),
            Icon(
              Icons.bookmark,
              size: 16,
              color: t.colorScheme.primary,
              semanticLabel: l.contactsSaved,
            ),
          ],
        ],
      ),
      subtitle: Text(
        [
          if (hasName) c.email,
          if (c.others.isNotEmpty) l.contactOthers(c.others.length),
          if (c.sentCount > 0) l.contactSent(c.sentCount),
          if (c.recvCount > 0) l.contactReceived(c.recvCount),
        ].join(' · '),
        overflow: TextOverflow.ellipsis,
      ),
      onTap: onEdit,
      trailing: IconButton(
        key: Key('contacts.remove.${c.email}'),
        tooltip: l.contactRemove(c.email),
        icon: const Icon(Icons.close),
        onPressed: onRemove,
      ),
    );
  }
}

typedef _ContactEdit = ({String email, String name, List<String>? others});

class _ContactDialog extends ConsumerStatefulWidget {
  const _ContactDialog({
    required this.email,
    required this.name,
    required this.existing,
    required this.others,
  });
  final String email;
  final String name;
  final bool existing;
  final List<String> others;

  @override
  ConsumerState<_ContactDialog> createState() => _ContactDialogState();
}

class _ContactDialogState extends ConsumerState<_ContactDialog> {
  final _form = GlobalKey<FormState>();
  late final _email = TextEditingController(text: widget.email);
  late final _name = TextEditingController(text: widget.name);
  late final _others = RecipientController(widget.others);
  late String _main = widget.email;
  String? _error;

  static final _valid = RegExp(
    r'^[^\s@,;"<>]+@[a-z0-9-]+(\.[a-z0-9-]+)+$',
    caseSensitive: false,
  );

  @override
  void dispose() {
    _email.dispose();
    _name.dispose();
    _others.dispose();
    super.dispose();
  }

  void _submit() {
    if (!_form.currentState!.validate()) return;
    final name = _name.text.trim();
    if (!widget.existing) {
      Navigator.of(context).pop((
        email: _email.text.trim().toLowerCase(),
        name: name,
        others: null,
      ));
      return;
    }
    _others.commitPending();
    if (!_others.allValid) {
      setState(() => _error = context.l10n.recipientInvalid);
      return;
    }
    final others = {
      widget.email,
      for (final o in _others.addresses) bareAddress(o).toLowerCase(),
    }.where((o) => o != _main).toList();
    final same =
        _main == widget.email &&
        others.length == widget.others.length &&
        others.every(widget.others.contains);
    Navigator.of(context)
        .pop((email: _main, name: name, others: same ? null : others));
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final fixed = widget.existing || widget.email.isNotEmpty;
    return AlertDialog(
      title: Text(widget.existing ? l.contactEdit : l.contactAdd),
      scrollable: true,
      content: Form(
        key: _form,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            TextFormField(
              key: const Key('contacts.name'),
              controller: _name,
              autofocus: true,
              maxLength: 200,
              decoration: InputDecoration(
                labelText: l.contactName,
                helperText: widget.existing ? l.contactNameHint : null,
                helperMaxLines: 4,
                counterText: '',
              ),
              onFieldSubmitted: (_) => _submit(),
            ),
            const SizedBox(height: 8),
            if (widget.others.isNotEmpty)
              DropdownButtonFormField<String>(
                key: const Key('contacts.main'),
                initialValue: _main,
                isExpanded: true,
                decoration: InputDecoration(labelText: l.contactMain),
                items: [
                  for (final a in [widget.email, ...widget.others])
                    DropdownMenuItem(
                      value: a,
                      child: Text(a, overflow: TextOverflow.ellipsis),
                    ),
                ],
                onChanged: (v) => _main = v ?? _main,
              )
            else
              TextFormField(
                key: const Key('contacts.email'),
                controller: _email,
                enabled: !fixed,
                keyboardType: TextInputType.emailAddress,
                decoration: InputDecoration(labelText: l.contactEmail),
                validator: (v) =>
                    _valid.hasMatch(v?.trim() ?? '') ? null : l.contactInvalid,
                onFieldSubmitted: (_) => _submit(),
              ),
            if (widget.existing) ...[
              const SizedBox(height: 12),
              RecipientField(
                key: const Key('contacts.others'),
                controller: _others,
                label: l.contactOthersLabel,
                suggest: (q) => ref.read(apiProvider).suggestContacts(q),
              ),
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Text(
                  _error ?? l.contactOthersHint,
                  style: Theme.of(context).textTheme.bodySmall?.copyWith(
                    color: _error == null
                        ? null
                        : Theme.of(context).colorScheme.error,
                  ),
                ),
              ),
            ],
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('contacts.save'),
          onPressed: _submit,
          child: Text(l.save),
        ),
      ],
    );
  }
}

/// Opens the group editor: a new group, or [group] to change or delete.
Future<void> editGroup(
  BuildContext context,
  WidgetRef ref, [
  ContactGroup? group,
]) async {
  final l = context.l10n;
  final r = await showDialog<_GroupEdit>(
    context: context,
    builder: (_) => _GroupDialog(group: group),
  );
  if (r == null || !context.mounted) return;
  final toasts = context.toasts;
  final api = ref.read(apiProvider);
  try {
    if (r.delete) {
      await api.deleteContactGroup(group!.id);
      toasts.show(l.cgroupDeleted(group.name));
    } else if (group == null) {
      await api.createContactGroup(r.name, r.members);
      toasts.show(l.cgroupSaved(r.name));
    } else {
      await api.updateContactGroup(group.id, name: r.name, members: r.members);
      toasts.show(l.cgroupSaved(r.name));
    }
    ref.invalidate(contactGroupsProvider);
  } on ApiException catch (e) {
    toasts.error(describeError(l, e));
  }
}

class _GroupList extends ConsumerWidget {
  const _GroupList({required this.query});
  final String query;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final t = Theme.of(context);
    return ref
        .watch(contactGroupsProvider)
        .when(
          loading: () => const Loading(),
          error: (e, _) => Center(child: Text(describeError(l, e))),
          data: (all) {
            final q = query.toLowerCase();
            final list = [
              for (final g in all)
                if (q.isEmpty ||
                    g.name.toLowerCase().contains(q) ||
                    g.members.any((m) => m.contains(q)))
                  g,
            ];
            if (list.isEmpty) {
              return Center(
                child: Padding(
                  padding: const EdgeInsets.all(24),
                  child: Text(
                    q.isNotEmpty ? l.contactsNoMatch : l.cgroupsEmpty,
                    textAlign: TextAlign.center,
                    style: t.textTheme.bodyMedium,
                  ),
                ),
              );
            }
            return ListView(
              padding: const EdgeInsets.only(bottom: 96),
              children: [
                for (final g in list)
                  ListTile(
                    key: Key('groups.row.${g.id}'),
                    leading: CircleAvatar(
                      backgroundColor: t.colorScheme.secondaryContainer,
                      foregroundColor: t.colorScheme.onSecondaryContainer,
                      child: const Icon(Icons.group_outlined),
                    ),
                    title: Text(g.name, overflow: TextOverflow.ellipsis),
                    subtitle: Text(
                      g.members.isEmpty
                          ? l.cgroupMembers(0)
                          : '${l.cgroupMembers(g.members.length)} · ${g.members.take(3).join(', ')}${g.members.length > 3 ? '…' : ''}',
                      overflow: TextOverflow.ellipsis,
                    ),
                    trailing: const Icon(Icons.chevron_right),
                    onTap: () => editGroup(context, ref, g),
                  ),
              ],
            );
          },
        );
  }
}

typedef _GroupEdit = ({String name, List<String> members, bool delete});

class _GroupDialog extends ConsumerStatefulWidget {
  const _GroupDialog({this.group});
  final ContactGroup? group;

  @override
  ConsumerState<_GroupDialog> createState() => _GroupDialogState();
}

class _GroupDialogState extends ConsumerState<_GroupDialog> {
  final _form = GlobalKey<FormState>();
  late final _name = TextEditingController(text: widget.group?.name ?? '');
  late final _members = RecipientController(widget.group?.members ?? const []);
  String? _error;

  @override
  void dispose() {
    _name.dispose();
    _members.dispose();
    super.dispose();
  }

  void _submit() {
    _members.commitPending();
    if (!_form.currentState!.validate()) return;
    if (!_members.allValid) {
      setState(() => _error = context.l10n.recipientInvalid);
      return;
    }
    Navigator.of(context).pop((
      name: _name.text.trim(),
      members: [for (final m in _members.addresses) bareAddress(m)],
      delete: false,
    ));
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final g = widget.group;
    return AlertDialog(
      title: Text(g == null ? l.cgroupAdd : l.cgroupEdit),
      scrollable: true,
      content: SizedBox(
        width: 480,
        child: Form(
          key: _form,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              TextFormField(
                key: const Key('groups.name'),
                controller: _name,
                autofocus: g == null,
                maxLength: 100,
                decoration: InputDecoration(
                  labelText: l.cgroupName,
                  counterText: '',
                ),
                validator: (v) =>
                    (v ?? '').trim().isEmpty ? l.cgroupNameRequired : null,
              ),
              const SizedBox(height: 8),
              RecipientField(
                key: const Key('groups.members'),
                controller: _members,
                label: l.cgroupMembersLabel,
                suggest: (q) => ref.read(apiProvider).suggestContacts(q),
              ),
              if (_error != null)
                Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: Text(
                    _error!,
                    style: TextStyle(
                      color: Theme.of(context).colorScheme.error,
                    ),
                  ),
                ),
              const SizedBox(height: 8),
              Text(l.cgroupHint, style: Theme.of(context).textTheme.bodySmall),
            ],
          ),
        ),
      ),
      actions: [
        if (g != null)
          TextButton(
            key: const Key('groups.delete'),
            onPressed: () =>
                Navigator.of(context)
                    .pop((name: g.name, members: g.members, delete: true)),
            child: Text(l.delete),
          ),
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('groups.save'),
          onPressed: _submit,
          child: Text(l.save),
        ),
      ],
    );
  }
}
