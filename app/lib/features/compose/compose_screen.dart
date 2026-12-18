import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../auth/session_controller.dart';
import 'compose_draft.dart';
import 'recipient_field.dart';

Future<void> openComposer(
  BuildContext context, [
  ComposeDraft draft = const ComposeDraft(),
]) {
  return Navigator.of(context).push(
    MaterialPageRoute<void>(
      fullscreenDialog: true,
      builder: (_) => ComposeScreen(draft: draft),
    ),
  );
}

/// Plain-text composer (Markdown/WYSIWYG comes later).
class ComposeScreen extends ConsumerStatefulWidget {
  const ComposeScreen({super.key, this.draft = const ComposeDraft()});
  final ComposeDraft draft;

  @override
  ConsumerState<ComposeScreen> createState() => _ComposeScreenState();
}

class _ComposeScreenState extends ConsumerState<ComposeScreen> {
  late final RecipientController _to = RecipientController(widget.draft.to);
  late final RecipientController _cc = RecipientController(widget.draft.cc);
  late final RecipientController _bcc = RecipientController(widget.draft.bcc);
  late final TextEditingController _subject = TextEditingController(
    text: widget.draft.subject,
  );
  late final TextEditingController _body = TextEditingController(
    text: widget.draft.body,
  );
  late bool _showCc = widget.draft.cc.isNotEmpty || widget.draft.bcc.isNotEmpty;
  String? _accountId;
  bool _sending = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    _accountId = widget.draft.accountId;
    for (final c in [_to, _cc, _bcc]) {
      c.addListener(_changed);
    }
  }

  void _changed() => setState(() {});

  @override
  void dispose() {
    for (final c in [_to, _cc, _bcc]) {
      c.dispose();
    }
    _subject.dispose();
    _body.dispose();
    super.dispose();
  }

  bool get _valid =>
      _accountId != null &&
      _to.addresses.isNotEmpty &&
      [_to, _cc, _bcc].every((c) => c.allValid && !c.hasPendingInvalid);

  Future<void> _send() async {
    for (final c in [_to, _cc, _bcc]) {
      c.commitPending();
    }
    if (!_valid) {
      setState(() => _error = context.l10n.composeInvalid);
      return;
    }
    setState(() {
      _sending = true;
      _error = null;
    });
    final l = context.l10n;
    try {
      await ref
          .read(apiProvider)
          .send(
            SendRequest(
              accountId: _accountId!,
              to: _to.addresses,
              cc: _cc.addresses,
              bcc: _bcc.addresses,
              subject: _subject.text.trim(),
              text: _body.text,
              inReplyToMessage: widget.draft.inReplyToMessage,
            ),
          );
      if (!mounted) return;
      ScaffoldMessenger.of(context)
          .showSnackBar(SnackBar(content: Text(l.messageSent)));
      Navigator.of(context).pop();
    } on NotFoundException {
      setState(() => _error = l.sendNotSupported);
    } on ApiException catch (e) {
      setState(() => _error = describeError(l, e));
    } finally {
      if (mounted) setState(() => _sending = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final accounts = ref.watch(accountsProvider).value ?? const <Account>[];
    if (_accountId == null && accounts.isNotEmpty) {
      _accountId = accounts.first.id;
    }
    if (_accountId != null &&
        accounts.isNotEmpty &&
        !accounts.any((a) => a.id == _accountId)) {
      _accountId = accounts.first.id;
    }

    return CallbackShortcuts(
      bindings: {
        const SingleActivator(LogicalKeyboardKey.enter, control: true): () {
          if (!_sending) _send();
        },
      },
      child: Scaffold(
        appBar: AppBar(
          title: Text(
            widget.draft.inReplyToMessage != null ? l.reply : l.compose,
          ),
          actions: [
            Padding(
              padding: const EdgeInsets.only(right: 12),
              child: FilledButton.icon(
                key: const Key('compose.send'),
                onPressed: _sending || !_valid ? null : _send,
                icon: _sending
                    ? const SizedBox.square(
                        dimension: 18,
                        child: CircularProgressIndicator(strokeWidth: 2),
                      )
                    : const Icon(Icons.send),
                label: Text(l.send),
              ),
            ),
          ],
        ),
        body: Center(
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 900),
            child: ListView(
              padding: const EdgeInsets.all(16),
              children: [
                if (accounts.isEmpty)
                  Text(
                    l.composeNoAccounts,
                    style: TextStyle(
                      color: Theme.of(context).colorScheme.error,
                    ),
                  )
                else
                  DropdownButtonFormField<String>(
                    key: const Key('compose.from'),
                    initialValue: _accountId,
                    decoration: InputDecoration(labelText: l.fromLabel),
                    items: [
                      for (final a in accounts)
                        DropdownMenuItem(
                          value: a.id,
                          child: Text(
                            a.displayName.isEmpty
                                ? a.email
                                : '${a.displayName} <${a.email}>',
                          ),
                        ),
                    ],
                    onChanged: (v) => setState(() => _accountId = v),
                  ),
                const SizedBox(height: 12),
                RecipientField(
                  key: const Key('compose.to'),
                  controller: _to,
                  label: l.toLabel,
                  trailing: _showCc
                      ? null
                      : TextButton(
                          onPressed: () => setState(() => _showCc = true),
                          child: Text(l.ccBccToggle),
                        ),
                ),
                if (_showCc) ...[
                  const SizedBox(height: 12),
                  RecipientField(
                    key: const Key('compose.cc'),
                    controller: _cc,
                    label: l.ccLabel,
                  ),
                  const SizedBox(height: 12),
                  RecipientField(
                    key: const Key('compose.bcc'),
                    controller: _bcc,
                    label: l.bccLabel,
                  ),
                ],
                const SizedBox(height: 12),
                TextField(
                  key: const Key('compose.subject'),
                  controller: _subject,
                  decoration: InputDecoration(labelText: l.subjectLabel),
                ),
                const SizedBox(height: 12),
                TextField(
                  key: const Key('compose.body'),
                  controller: _body,
                  minLines: 12,
                  maxLines: null,
                  keyboardType: TextInputType.multiline,
                  decoration: InputDecoration(
                    hintText: l.bodyHint,
                    alignLabelWithHint: true,
                  ),
                ),
                if (_error != null) ...[
                  const SizedBox(height: 12),
                  Text(
                    _error!,
                    key: const Key('compose.error'),
                    style: TextStyle(
                      color: Theme.of(context).colorScheme.error,
                    ),
                  ),
                ],
              ],
            ),
          ),
        ),
      ),
    );
  }
}
