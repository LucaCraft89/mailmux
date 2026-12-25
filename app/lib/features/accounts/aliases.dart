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

class _AliasDialog extends ConsumerStatefulWidget {
  const _AliasDialog(this.account);
  final Account account;

  @override
  ConsumerState<_AliasDialog> createState() => _AliasDialogState();
}

class _AliasDialogState extends ConsumerState<_AliasDialog> {
  late final _text = TextEditingController(
    text: [
      for (final a in widget.account.aliases)
        if (widget.account.aliasNames[a] case final name?) '$name <$a>' else a,
    ].join('\n'),
  );
  List<String> _found = const [];
  bool _busy = false;
  String? _error;

  @override
  void initState() {
    super.initState();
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

  /// Each an address, or `Name <address>`.
  List<String> get _typed => [
    for (final line in _text.text.split(RegExp(r'[\n,;]')))
      if (line.contains('<'))
        line.trim()
      else
        ...line.split(RegExp(r'\s+')).where((a) => a.isNotEmpty),
  ];

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    final l = context.l10n;
    final list = _typed;
    final bad = list.where((a) => !isValidEmail(bareAddress(a))).firstOrNull;
    if (bad != null) {
      setState(() => _error = l.aliasInvalid(bad));
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await ref.read(apiProvider).setAliases(widget.account.id, list);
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

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final typed = _typed.map((a) => bareAddress(a).toLowerCase()).toSet();
    final found = _found.where((a) => !typed.contains(a)).toList();
    return AlertDialog(
      title: Text(l.aliases),
      scrollable: true,
      content: SizedBox(
        width: 420,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(l.aliasesIntro(widget.account.email)),
            const SizedBox(height: 16),
            TextField(
              key: const Key('aliases.text'),
              controller: _text,
              autofocus: true,
              autocorrect: false,
              minLines: 3,
              maxLines: 8,
              keyboardType: TextInputType.multiline,
              decoration: InputDecoration(
                labelText: l.aliasesField,
                alignLabelWithHint: true,
                errorText: _error,
                errorMaxLines: 3,
              ),
              onChanged: (_) => setState(() {}),
            ),
            if (found.isNotEmpty) ...[
              const SizedBox(height: 16),
              Text(
                l.aliasesFound,
                style: Theme.of(context).textTheme.bodySmall,
              ),
              const SizedBox(height: 8),
              Wrap(
                spacing: 8,
                runSpacing: 8,
                children: [
                  for (final a in found)
                    ActionChip(
                      avatar: const Icon(Icons.add),
                      label: Text(a),
                      onPressed: () => setState(
                        () => _text.text = [..._typed, a].join('\n'),
                      ),
                    ),
                ],
              ),
            ],
          ],
        ),
      ),
      actions: [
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
