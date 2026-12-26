import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/util/emails.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import 'accounts_controller.dart';

/// Edits the further addresses that reach an account's mailbox.
Future<void> editAliases(BuildContext context, Account account) =>
    showDialog<void>(context: context, builder: (_) => _AliasDialog(account));

/// The most the server takes.
const _most = 50;

/// One address and the name it sends with.
class _Entry {
  _Entry([String address = '', String name = ''])
    : address = TextEditingController(text: address),
      name = TextEditingController(text: name);

  final TextEditingController name;
  final TextEditingController address;
  final start = FocusNode();
  final focus = FocusNode();
  String? error;

  String get bare => bareAddress(address.text);
  bool get isEmpty => address.text.trim().isEmpty && name.text.trim().isEmpty;

  void dispose() {
    name.dispose();
    address.dispose();
    start.dispose();
    focus.dispose();
  }
}

class _AliasDialog extends ConsumerStatefulWidget {
  const _AliasDialog(this.account);
  final Account account;

  @override
  ConsumerState<_AliasDialog> createState() => _AliasDialogState();
}

class _AliasDialogState extends ConsumerState<_AliasDialog> {
  late final List<_Entry> _entries = [
    for (final a in widget.account.aliases)
      _Entry(a, widget.account.aliasNames[a] ?? ''),
  ];
  List<String> _found = const [];
  bool _busy = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    if (_entries.isEmpty) _entries.add(_Entry());
    _find();
  }

  Future<void> _find() async {
    try {
      final found = await ref.read(apiProvider).findAliases(widget.account.id);
      if (mounted) setState(() => _found = found);
    } on ApiException {
      // Only suggestions: they can be typed.
    }
  }

  @override
  void dispose() {
    for (final e in _entries) {
      e.dispose();
    }
    super.dispose();
  }

  void _add([String address = '']) {
    final empty = _entries.where((e) => e.isEmpty).firstOrNull;
    setState(() {
      if (address.isNotEmpty && empty != null) {
        empty.address.text = address;
      } else {
        _entries.add(_Entry(address));
      }
    });
    if (address.isEmpty) {
      final added = _entries.last;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) added.start.requestFocus();
      });
    }
  }

  void _remove(_Entry e) {
    setState(() => _entries.remove(e));
    // Its fields are still on screen until the next frame.
    WidgetsBinding.instance.addPostFrameCallback((_) => e.dispose());
  }

  /// Pasted as mail programs write it, `"Name" <address>`: to its fields.
  void _typed(_Entry e, String text) {
    final m = RegExp(r'^([^<]*)<([^<>]*)>').firstMatch(text.trim());
    setState(() {
      e.error = null;
      _error = null;
      if (m == null) return;
      final name = m[1]!.trim().replaceAll(RegExp(r'^["“”]+|["“”]+$'), '');
      e.address.text = m[2]!.trim();
      if (name.isNotEmpty) e.name.text = name.trim();
    });
  }

  Future<void> _save() async {
    final l = context.l10n;
    final list = _entries.where((e) => !e.isEmpty).toList();
    setState(() {
      _error = null;
      for (final e in list) {
        e.error = e.address.text.trim().isEmpty
            ? l.aliasNoAddress
            : isValidEmail(e.bare)
            ? null
            : l.aliasInvalid(e.address.text.trim());
      }
    });
    final bad = list.where((e) => e.error != null).firstOrNull;
    if (bad != null) {
      bad.focus.requestFocus();
      return;
    }
    setState(() => _busy = true);
    // What would end the name or the address.
    String name(_Entry e) =>
        e.name.text.replaceAll(RegExp(r'["<>\x00-\x1f]'), ' ').trim();
    try {
      await ref.read(apiProvider).setAliases(widget.account.id, [
        for (final e in list)
          name(e).isEmpty ? e.bare : '${name(e)} <${e.bare}>',
      ]);
      ref.invalidate(accountsProvider);
      if (mounted) Navigator.pop(context);
    } on ApiException catch (e) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _error = e.message == 'alias_taken'
            ? l.aliasTaken
            : describeError(l, e);
      });
    }
  }

  Widget _row(BuildContext context, int i) {
    final l = context.l10n;
    final e = _entries[i];
    final name = TextField(
      key: Key('aliases.name.$i'),
      controller: e.name,
      focusNode: e.start,
      textCapitalization: TextCapitalization.words,
      textInputAction: TextInputAction.next,
      decoration: InputDecoration(labelText: l.aliasName, isDense: true),
      onChanged: (t) {
        if (t.contains('@')) _typed(e, t);
      },
    );
    final address = TextField(
      key: Key('aliases.address.$i'),
      controller: e.address,
      focusNode: e.focus,
      autocorrect: false,
      keyboardType: TextInputType.emailAddress,
      decoration: InputDecoration(
        labelText: l.aliasAddress,
        isDense: true,
        errorText: e.error,
        errorMaxLines: 3,
      ),
      onChanged: (t) => _typed(e, t),
    );
    return Padding(
      key: ObjectKey(e),
      padding: const EdgeInsets.only(bottom: 16),
      child: Row(
        children: [
          Expanded(
            child: LayoutBuilder(
              builder: (context, box) => box.maxWidth < 400
                  ? Column(children: [name, const SizedBox(height: 8), address])
                  : Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Expanded(flex: 2, child: name),
                        const SizedBox(width: 8),
                        Expanded(flex: 3, child: address),
                      ],
                    ),
            ),
          ),
          const SizedBox(width: 4),
          IconButton(
            key: Key('aliases.remove.$i'),
            tooltip: l.remove,
            icon: const Icon(Icons.close),
            onPressed: _busy ? null : () => _remove(e),
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final theme = Theme.of(context);
    final typed = _entries.map((e) => e.bare).toSet();
    final found = _found.where((a) => !typed.contains(a)).toList();
    final full = _entries.length >= _most;
    return AlertDialog(
      title: Text(l.aliases),
      insetPadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 24),
      content: SizedBox(
        width: 560,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(l.aliasesIntro(widget.account.email)),
              const SizedBox(height: 20),
              for (var i = 0; i < _entries.length; i++) _row(context, i),
              TextButton.icon(
                key: const Key('aliases.add'),
                onPressed: _busy || full ? null : _add,
                icon: const Icon(Icons.add),
                label: Text(l.aliasAdd),
              ),
              if (found.isNotEmpty && !full) ...[
                const SizedBox(height: 16),
                Text(l.aliasesFound, style: theme.textTheme.bodySmall),
                const SizedBox(height: 8),
                Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  children: [
                    for (final a in found)
                      ActionChip(
                        avatar: const Icon(Icons.add),
                        label: Text(a),
                        onPressed: () => _add(a),
                      ),
                  ],
                ),
              ],
            ],
          ),
        ),
      ),
      actions: [
        // Beside the buttons: seen however far the list is scrolled.
        if (_error != null)
          Padding(
            padding: const EdgeInsets.only(bottom: 8),
            child: Text(
              _error!,
              style: TextStyle(color: theme.colorScheme.error),
            ),
          ),
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('aliases.save'),
          onPressed: _busy ? null : _save,
          child: Text(l.save),
        ),
      ],
    );
  }
}
