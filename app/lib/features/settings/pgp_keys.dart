import 'dart:convert';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/files/file_saver.dart';
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../core/widgets/loading.dart';
import '../../core/widgets/page_column.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../auth/session_controller.dart';
import '../mail/mail_controllers.dart';
import '../mail/signed_mail.dart' show spacedKey;

/// The user's own OpenPGP keys. Null on servers before 0.1.0-beta.10.
final pgpKeysProvider = FutureProvider.autoDispose<List<PgpKey>?>((ref) async {
  try {
    return await ref.watch(apiProvider).pgpKeys();
  } on NotFoundException {
    return null;
  }
});

/// Reads a key file the user picks; replaced in tests.
final keyFilePickerProvider = Provider<Future<Uint8List?> Function()>(
  (ref) => () async {
    final files = await FilePicker.pickFiles();
    return files.isEmpty ? null : await files.first.xFile.readAsBytes();
  },
);

String _describe(AppLocalizations l, ApiException e) => switch (e.message) {
  'key_passphrase' => l.pgpWrongPassphrase,
  'key_public_only' => l.pgpPublicOnly,
  'key_cannot_decrypt' => l.pgpCannotDecrypt,
  'key_unreadable' => l.pgpUnreadable,
  'key_other_address' => l.pgpOtherAddress,
  'key_cannot_encrypt' => l.pgpCannotEncrypt,
  _ => describeError(l, e),
};

/// Settings › Sign-in and security › Encrypted mail.
class PgpKeysScreen extends ConsumerWidget {
  const PgpKeysScreen({super.key});

  Future<void> _added(
    BuildContext context,
    WidgetRef ref,
    WidgetBuilder dialog,
  ) async {
    final l = context.l10n;
    final toasts = context.toasts;
    final key = await showDialog<PgpKey>(context: context, builder: dialog);
    if (key == null || !context.mounted) return;
    ref
      ..invalidate(pgpKeysProvider)
      // What could not be read may be now.
      ..invalidate(messageBodyProvider);
    toasts.show(l.pgpAdded);
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final t = Theme.of(context);
    final async = ref.watch(pgpKeysProvider);
    final keys = async.value;
    return Scaffold(
      appBar: AppBar(title: Text(l.pgpTitle)),
      body: PageColumn(
        maxWidth: 640,
        child: keys == null
            ? Center(
                child: async.hasError
                    ? Text(describeError(l, async.error!))
                    : const Loading(),
              )
            : ListView(
                padding: const EdgeInsets.all(16),
                children: [
                  Text(l.pgpIntro),
                  const SizedBox(height: 16),
                  Wrap(
                    spacing: 8,
                    runSpacing: 8,
                    children: [
                      FilledButton.icon(
                        key: const Key('pgp.import'),
                        onPressed: () =>
                            _added(context, ref, (_) => const _ImportDialog()),
                        icon: const Icon(Icons.key_outlined),
                        label: Text(l.pgpImport),
                      ),
                      OutlinedButton.icon(
                        key: const Key('pgp.new'),
                        onPressed: () =>
                            _added(context, ref, (_) => const _NewDialog()),
                        icon: const Icon(Icons.add),
                        label: Text(l.pgpNew),
                      ),
                    ],
                  ),
                  const SizedBox(height: 16),
                  for (final k in keys) _KeyCard(k),
                  const SizedBox(height: 8),
                  Text(
                    l.pgpStored,
                    style: t.textTheme.bodySmall?.copyWith(
                      color: t.colorScheme.onSurfaceVariant,
                    ),
                  ),
                ],
              ),
      ),
    );
  }
}

class _KeyCard extends ConsumerWidget {
  const _KeyCard(this.k);
  final PgpKey k;

  String get _file => k.addresses.firstOrNull ?? 'key';

  Future<void> _save(BuildContext context, String name, String text) async {
    final l = context.l10n;
    final toasts = context.toasts;
    final path = await saveBytes(name, utf8.encode(text));
    toasts.show(path == null ? l.downloadStarted : l.savedTo(path));
  }

  Future<void> _export(BuildContext context) async {
    final file = await showDialog<String>(
      context: context,
      builder: (_) => _ExportDialog(k),
    );
    if (file != null && context.mounted) {
      await _save(context, '$_file.private.asc', file);
    }
  }

  Future<void> _remove(BuildContext context, WidgetRef ref) async {
    final l = context.l10n;
    final toasts = context.toasts;
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(l.pgpRemoveTitle),
        content: Text(l.pgpRemoveBody),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: Text(l.cancel),
          ),
          FilledButton(
            key: const Key('pgp.remove.confirm'),
            onPressed: () => Navigator.pop(context, true),
            child: Text(l.passkeyRemove),
          ),
        ],
      ),
    );
    if (ok != true || !context.mounted) return;
    try {
      await ref.read(apiProvider).removePgpKey(k.fingerprint);
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
    if (!context.mounted) return;
    ref
      ..invalidate(pgpKeysProvider)
      ..invalidate(messageBodyProvider);
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final t = Theme.of(context);
    final locale = Localizations.localeOf(context).toString();
    return Card.outlined(
      key: Key('pgp.${k.fingerprint}'),
      margin: const EdgeInsets.only(bottom: 12),
      child: Padding(
        padding: const EdgeInsets.fromLTRB(16, 12, 4, 12),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                spacing: 4,
                children: [
                  for (final a in k.addresses)
                    Text(a, style: t.textTheme.titleSmall),
                  if (k.madeAt case final at?)
                    Text(
                      l.pgpMade(formatRelativeDate(at, locale: locale)),
                      style: t.textTheme.bodySmall,
                    ),
                  SelectableText(
                    spacedKey(k.fingerprint),
                    style: t.textTheme.bodySmall?.copyWith(
                      color: t.colorScheme.onSurfaceVariant,
                    ),
                  ),
                ],
              ),
            ),
            MenuAnchor(
              menuChildren: [
                MenuItemButton(
                  key: const Key('pgp.copy'),
                  leadingIcon: const Icon(Icons.copy),
                  onPressed: () {
                    Clipboard.setData(ClipboardData(text: k.publicKey));
                    context.toasts.show(l.copied);
                  },
                  child: Text(l.pgpCopyPublic),
                ),
                MenuItemButton(
                  leadingIcon: const Icon(Icons.download),
                  onPressed: () => _save(context, '$_file.asc', k.publicKey),
                  child: Text(l.pgpSavePublic),
                ),
                MenuItemButton(
                  key: const Key('pgp.export'),
                  leadingIcon: const Icon(Icons.key_outlined),
                  onPressed: () => _export(context),
                  child: Text(l.pgpSaveWhole),
                ),
                MenuItemButton(
                  key: const Key('pgp.remove'),
                  leadingIcon: const Icon(Icons.delete_outline),
                  onPressed: () => _remove(context, ref),
                  child: Text(l.passkeyRemove),
                ),
              ],
              builder: (_, menu, _) => IconButton(
                key: const Key('pgp.menu'),
                tooltip: MaterialLocalizations.of(context).showMenuTooltip,
                onPressed: () => menu.isOpen ? menu.close() : menu.open(),
                icon: const Icon(Icons.more_vert),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// A dialog that asks the server for something, and stays open to say what
/// went wrong.
abstract class _AskState<W extends ConsumerStatefulWidget, T extends Object>
    extends ConsumerState<W> {
  String? error;
  bool busy = false;

  String get title;
  String get button;
  bool get ready;
  Future<T> ask();
  List<Widget> fields(AppLocalizations l);

  Future<void> send() async {
    if (busy || !ready) return;
    setState(() {
      busy = true;
      error = null;
    });
    try {
      final got = await ask();
      if (mounted) Navigator.pop(context, got);
    } on ApiException catch (e) {
      if (mounted) setState(() => error = _describe(context.l10n, e));
    } finally {
      if (mounted) setState(() => busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    return AlertDialog(
      title: Text(title),
      scrollable: true,
      content: SizedBox(
        width: 440,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          spacing: 12,
          children: [
            ...fields(l),
            if (error case final e?)
              Text(
                e,
                key: const Key('pgp.error'),
                style: TextStyle(color: cs.error),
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
          key: const Key('pgp.ok'),
          onPressed: busy || !ready ? null : send,
          child: Text(button),
        ),
      ],
    );
  }
}

/// A key from a file, or pasted.
mixin _KeyField<W extends ConsumerStatefulWidget, T extends Object>
    on _AskState<W, T> {
  late final _key = TextEditingController()..addListener(() => setState(() {}));

  @override
  bool get ready => _key.text.trim().isNotEmpty;

  @override
  void dispose() {
    _key.dispose();
    super.dispose();
  }

  Future<void> _pick() async {
    final bytes = await ref.read(keyFilePickerProvider)();
    if (bytes == null || !mounted) return;
    final text = utf8.decode(bytes, allowMalformed: true);
    if (!text.contains('-----BEGIN PGP')) {
      setState(() => error = context.l10n.pgpUnreadable);
      return;
    }
    error = null;
    _key.text = text.trim();
  }

  List<Widget> keyFields(AppLocalizations l) => [
    OutlinedButton.icon(
      key: const Key('pgp.file'),
      onPressed: _pick,
      icon: const Icon(Icons.file_open_outlined),
      label: Text(l.pgpChooseFile),
    ),
    TextField(
      key: const Key('pgp.key'),
      controller: _key,
      minLines: 3,
      maxLines: 5,
      autocorrect: false,
      enableSuggestions: false,
      style: const TextStyle(fontFamily: 'monospace', fontSize: 12),
      decoration: InputDecoration(
        labelText: l.pgpPaste,
        alignLabelWithHint: true,
      ),
    ),
  ];
}

/// Takes somebody else's public key, to write to them encrypted. Pops true.
class TheirKeyDialog extends ConsumerStatefulWidget {
  const TheirKeyDialog(this.address, {super.key});
  final String address;

  @override
  ConsumerState<TheirKeyDialog> createState() => _TheirKeyDialogState();
}

class _TheirKeyDialogState extends _AskState<TheirKeyDialog, bool>
    with _KeyField {
  @override
  String get title => context.l10n.encryptAddKeyOf(widget.address);
  @override
  String get button => context.l10n.pgpAdd;
  @override
  Future<bool> ask() async {
    await ref.read(apiProvider).giveKey(widget.address, _key.text.trim());
    return true;
  }

  @override
  List<Widget> fields(AppLocalizations l) => [
    Text(l.encryptAddKeyHelp),
    ...keyFields(l),
  ];
}

class _ImportDialog extends ConsumerStatefulWidget {
  const _ImportDialog();

  @override
  ConsumerState<_ImportDialog> createState() => _ImportDialogState();
}

class _ImportDialogState extends _AskState<_ImportDialog, PgpKey>
    with _KeyField {
  final _passphrase = TextEditingController();

  @override
  void dispose() {
    _passphrase.dispose();
    super.dispose();
  }

  @override
  String get title => context.l10n.pgpImport;
  @override
  String get button => context.l10n.pgpAdd;
  @override
  Future<PgpKey> ask() =>
      ref.read(apiProvider).addPgpKey(_key.text.trim(), _passphrase.text);

  @override
  List<Widget> fields(AppLocalizations l) => [
    Text(l.pgpImportHelp),
    ...keyFields(l),
    TextField(
      key: const Key('pgp.passphrase'),
      controller: _passphrase,
      obscureText: true,
      autocorrect: false,
      enableSuggestions: false,
      onSubmitted: (_) => send(),
      decoration: InputDecoration(
        labelText: l.pgpPassphrase,
        helperText: l.pgpPassphraseHelp,
        helperMaxLines: 2,
      ),
    ),
  ];
}

class _NewDialog extends ConsumerStatefulWidget {
  const _NewDialog();

  @override
  ConsumerState<_NewDialog> createState() => _NewDialogState();
}

class _NewDialogState extends _AskState<_NewDialog, PgpKey> {
  late final List<String> _all = [
    for (final a in ref.read(accountsProvider).value ?? const <Account>[]) ...[
      a.email,
      ...a.aliases,
    ],
  ];
  late String? _address = _all.firstOrNull;

  @override
  String get title => context.l10n.pgpNew;
  @override
  String get button => context.l10n.pgpMake;
  @override
  bool get ready => _address != null;
  @override
  Future<PgpKey> ask() => ref
      .read(apiProvider)
      .newPgpKey(_address!, ref.read(currentUserProvider)?.displayName ?? '');

  @override
  List<Widget> fields(AppLocalizations l) => [
    Text(l.pgpNewHelp),
    DropdownButtonFormField<String>(
      key: const Key('pgp.address'),
      initialValue: _address,
      isExpanded: true,
      decoration: InputDecoration(labelText: l.pgpFor),
      items: [
        for (final a in _all)
          DropdownMenuItem(
            value: a,
            child: Text(a, overflow: TextOverflow.ellipsis),
          ),
      ],
      onChanged: (v) => setState(() => _address = v),
    ),
  ];
}

class _ExportDialog extends ConsumerStatefulWidget {
  const _ExportDialog(this.k);
  final PgpKey k;

  @override
  ConsumerState<_ExportDialog> createState() => _ExportDialogState();
}

class _ExportDialogState extends _AskState<_ExportDialog, String> {
  late final _passphrase = TextEditingController()
    ..addListener(() => setState(() {}));

  @override
  void dispose() {
    _passphrase.dispose();
    super.dispose();
  }

  @override
  String get title => context.l10n.pgpSaveWhole;
  @override
  String get button => context.l10n.save;
  @override
  bool get ready => _passphrase.text.length >= 8;
  @override
  Future<String> ask() => ref
      .read(apiProvider)
      .exportPgpKey(widget.k.fingerprint, _passphrase.text);

  @override
  List<Widget> fields(AppLocalizations l) => [
    Text(l.pgpExportHelp),
    TextField(
      key: const Key('pgp.passphrase'),
      controller: _passphrase,
      obscureText: true,
      autofocus: true,
      autocorrect: false,
      enableSuggestions: false,
      onSubmitted: (_) => send(),
      decoration: InputDecoration(
        labelText: l.pgpNewPassphrase,
        helperText: l.pgpNewPassphraseHelp,
      ),
    ),
  ];
}
