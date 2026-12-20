import 'dart:async';
import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../core/widgets/sender_avatar.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../compose/body_editor.dart' show filePickerProvider;

/// Rows fetched per search; enough for most books, and search narrows it.
const contactsPage = 300;

typedef ContactQuery = ({String q, bool saved});

final contactBookProvider = FutureProvider.autoDispose
    .family<List<Contact>, ContactQuery>(
      (ref, k) => ref
          .watch(apiProvider)
          .contactBook(q: k.q, saved: k.saved, limit: contactsPage),
    );

/// Asks for a name and saves [email] to the address book. With [existing]
/// it edits that contact's name.
Future<void> editContact(
  BuildContext context,
  WidgetRef ref, {
  String email = '',
  String name = '',
  bool existing = false,
}) async {
  final l = context.l10n;
  final r = await showDialog<(String, String)>(
    context: context,
    builder: (_) =>
        _ContactDialog(email: email, name: name, existing: existing),
  );
  if (r == null || !context.mounted) return;
  final toasts = context.toasts;
  try {
    await ref.read(apiProvider).saveContact(r.$1, r.$2);
    toasts.show(l.contactSaved(r.$1));
    ref.invalidate(contactBookProvider);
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
  bool _saved = false;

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
    try {
      await ref.read(apiProvider).hideContact(c.email);
      ref.invalidate(contactBookProvider);
      toasts.show(l.contactRemoved(c.email));
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
  }

  Future<void> _import() async {
    final l = context.l10n;
    final toasts = context.toasts;
    final files = await ref.read(filePickerProvider)(images: false);
    if (files.isEmpty) return;
    final String text;
    try {
      text = utf8.decode(files.first.bytes, allowMalformed: true);
    } on FormatException {
      toasts.error(l.contactsImportNotVcard);
      return;
    }
    if (!text.toUpperCase().contains('BEGIN:VCARD')) {
      toasts.error(l.contactsImportNotVcard);
      return;
    }
    try {
      final n = await ref.read(apiProvider).importVcard(text);
      toasts.show(l.contactsImported(n));
      ref.invalidate(contactBookProvider);
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final async = ref.watch(contactBookProvider((q: _q, saved: _saved)));
    return Scaffold(
      appBar: AppBar(
        title: Text(l.contactsTitle),
        actions: [
          IconButton(
            key: const Key('contacts.import'),
            tooltip: l.contactsImport,
            icon: const Icon(Icons.upload_file),
            onPressed: _import,
          ),
        ],
      ),
      floatingActionButton: FloatingActionButton.extended(
        key: const Key('contacts.add'),
        onPressed: () => editContact(context, ref),
        icon: const Icon(Icons.person_add_alt),
        label: Text(l.contactAdd),
      ),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 640),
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
                padding: const EdgeInsets.symmetric(
                  horizontal: 16,
                  vertical: 4,
                ),
                child: SizedBox(
                  width: double.infinity,
                  child: SegmentedButton<bool>(
                    key: const Key('contacts.filter'),
                    showSelectedIcon: false,
                    segments: [
                      ButtonSegment(value: false, label: Text(l.contactsAll)),
                      ButtonSegment(value: true, label: Text(l.contactsSaved)),
                    ],
                    selected: {_saved},
                    onSelectionChanged: (s) => setState(() => _saved = s.first),
                  ),
                ),
              ),
              Expanded(
                child: async.when(
                  loading: () =>
                      const Center(child: CircularProgressIndicator()),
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

class _ContactDialog extends StatefulWidget {
  const _ContactDialog({
    required this.email,
    required this.name,
    required this.existing,
  });
  final String email;
  final String name;
  final bool existing;

  @override
  State<_ContactDialog> createState() => _ContactDialogState();
}

class _ContactDialogState extends State<_ContactDialog> {
  final _form = GlobalKey<FormState>();
  late final _email = TextEditingController(text: widget.email);
  late final _name = TextEditingController(text: widget.name);

  static final _valid = RegExp(
    r'^[^\s@,;"<>]+@[a-z0-9-]+(\.[a-z0-9-]+)+$',
    caseSensitive: false,
  );

  @override
  void dispose() {
    _email.dispose();
    _name.dispose();
    super.dispose();
  }

  void _submit() {
    if (!_form.currentState!.validate()) return;
    Navigator.of(context)
        .pop((_email.text.trim().toLowerCase(), _name.text.trim()));
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final fixed = widget.existing || widget.email.isNotEmpty;
    return AlertDialog(
      title: Text(widget.existing ? l.contactEdit : l.contactAdd),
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
