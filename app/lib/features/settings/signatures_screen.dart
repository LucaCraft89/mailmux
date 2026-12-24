import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../auth/session_controller.dart';
import '../compose/signature.dart';

/// One signature per account.
class SignaturesScreen extends ConsumerWidget {
  const SignaturesScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final accounts = ref.watch(accountsProvider).value ?? const <Account>[];
    final all = ref.watch(signaturesProvider);
    String summary(MailSignature? s) {
      if (s == null || s.isEmpty) return l.signatureNone;
      final text = s.text.isEmpty ? s.reply! : s.text;
      return text.trim().replaceAll(RegExp(r'\s*\n\s*'), ' · ');
    }

    return Scaffold(
      appBar: AppBar(title: Text(l.signatures)),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 760),
          child: ListView(
            padding: const EdgeInsets.all(16),
            children: [
              for (final a in accounts)
                Card.outlined(
                  clipBehavior: Clip.antiAlias,
                  child: ListTile(
                    key: Key('signature.${a.id}'),
                    leading: CircleAvatar(
                      radius: 8,
                      backgroundColor: Color(a.colorValue),
                    ),
                    title: Text(a.email),
                    subtitle: Text(
                      summary(all[a.id]),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                    trailing: const Icon(Icons.chevron_right),
                    onTap: () => Navigator.of(context).push(
                      MaterialPageRoute<void>(
                        builder: (_) => SignatureEditor(account: a),
                      ),
                    ),
                  ),
                ),
              if (accounts.isEmpty) Text(l.composeNoAccounts),
            ],
          ),
        ),
      ),
    );
  }
}

enum _Replies { same, none, other }

class SignatureEditor extends ConsumerStatefulWidget {
  const SignatureEditor({super.key, required this.account});
  final Account account;

  @override
  ConsumerState<SignatureEditor> createState() => _SignatureEditorState();
}

class _SignatureEditorState extends ConsumerState<SignatureEditor> {
  late final MailSignature _was =
      ref.read(signaturesProvider)[widget.account.id] ?? const MailSignature();
  late final _text = TextEditingController(text: _was.text);
  late final _reply = TextEditingController(text: _was.reply);
  late _Replies _replies = switch (_was.reply) {
    null => _Replies.same,
    '' => _Replies.none,
    _ => _Replies.other,
  };
  bool _everywhere = false;

  @override
  void dispose() {
    _text.dispose();
    _reply.dispose();
    super.dispose();
  }

  void _save() {
    final accounts = ref.read(accountsProvider).value ?? const <Account>[];
    saveSignature(
      ref,
      _everywhere ? [for (final a in accounts) a.id] : [widget.account.id],
      MailSignature(
        text: _text.text.trim(),
        reply: switch (_replies) {
          _Replies.same => null,
          _Replies.none => '',
          _Replies.other => _reply.text.trim(),
        },
      ),
    );
    final toasts = context.toasts;
    final saved = context.l10n.signatureSaved;
    Navigator.of(context).pop();
    toasts.show(saved);
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final many = (ref.watch(accountsProvider).value?.length ?? 0) > 1;
    final example = fillSignature(
      _text.text,
      account: widget.account,
      userName: ref.watch(currentUserProvider)?.displayName ?? '',
      locale: Localizations.localeOf(context).toLanguageTag(),
    ).trim();
    Widget field(String key, TextEditingController c, String label) =>
        TextField(
          key: Key(key),
          controller: c,
          minLines: 4,
          maxLines: null,
          maxLength: maxSignature,
          // The count only matters near the limit.
          buildCounter:
              (_, {required currentLength, required isFocused, maxLength}) =>
                  currentLength > maxSignature - 200
                  ? Text('$currentLength/$maxLength')
                  : null,
          keyboardType: TextInputType.multiline,
          textCapitalization: TextCapitalization.sentences,
          decoration: InputDecoration(
            labelText: label,
            alignLabelWithHint: true,
          ),
          onChanged: (_) => setState(() {}),
        );
    return Scaffold(
      appBar: AppBar(
        title: Text(widget.account.email, overflow: TextOverflow.ellipsis),
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 12),
            child: FilledButton(
              key: const Key('signature.save'),
              onPressed: _save,
              child: Text(l.save),
            ),
          ),
        ],
      ),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 760),
          child: ListView(
            padding: const EdgeInsets.all(16),
            children: [
              field('signature.text', _text, l.signatureNew),
              const SizedBox(height: 8),
              Text(
                l.signatureHelp('{name}', '{email}', '{date}'),
                style: t.textTheme.bodySmall?.copyWith(
                  color: t.colorScheme.onSurfaceVariant,
                ),
              ),
              if (example.isNotEmpty && example != _text.text.trim()) ...[
                const SizedBox(height: 12),
                Text(
                  example,
                  key: const Key('signature.example'),
                  style: t.textTheme.bodyMedium,
                ),
              ],
              const SizedBox(height: 24),
              DropdownButtonFormField<_Replies>(
                key: const Key('signature.replies'),
                initialValue: _replies,
                isExpanded: true,
                decoration: InputDecoration(labelText: l.signatureReplies),
                items: [
                  for (final r in _Replies.values)
                    DropdownMenuItem(
                      key: Key('signature.replies.${r.name}'),
                      value: r,
                      child: Text(switch (r) {
                        _Replies.same => l.signatureSame,
                        _Replies.none => l.signatureNone,
                        _Replies.other => l.signatureOther,
                      }),
                    ),
                ],
                onChanged: (v) => setState(() => _replies = v ?? _replies),
              ),
              if (_replies == _Replies.other) ...[
                const SizedBox(height: 12),
                field('signature.reply', _reply, l.signatureReplies),
              ],
              if (many)
                CheckboxListTile(
                  key: const Key('signature.everywhere'),
                  contentPadding: EdgeInsets.zero,
                  controlAffinity: ListTileControlAffinity.leading,
                  title: Text(l.signatureEverywhere),
                  value: _everywhere,
                  onChanged: (v) => setState(() => _everywhere = v ?? false),
                ),
            ],
          ),
        ),
      ),
    );
  }
}
