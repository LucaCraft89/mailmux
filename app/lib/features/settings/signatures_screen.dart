import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../accounts/address_marks.dart';
import '../accounts/accounts_controller.dart';
import '../auth/session_controller.dart';
import '../compose/signature.dart';
import '../../core/widgets/page_column.dart';

/// One signature per address.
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

    Widget row(Account a, [String? address]) {
      final own = all[signatureKey(a, address)];
      return ListTile(
        key: Key('signature.${signatureKey(a, address)}'),
        dense: address != null,
        contentPadding: EdgeInsetsDirectional.only(
          start: address == null ? 16 : 32,
          end: 16,
        ),
        leading: CircleAvatar(
          radius: address == null ? 8 : 6,
          backgroundColor: ref
              .watch(addressColorsProvider)
              .of(address == null ? a : a.copyWith(email: address)),
        ),
        title: Text(address ?? a.email, overflow: TextOverflow.ellipsis),
        subtitle: Text(
          address != null && own == null
              ? l.signatureLikeMain(a.email)
              : summary(own),
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        ),
        trailing: const Icon(Icons.chevron_right),
        onTap: () => Navigator.of(context).push(
          MaterialPageRoute<void>(
            builder: (_) => SignatureEditor(account: a, address: address),
          ),
        ),
      );
    }

    return Scaffold(
      appBar: AppBar(title: Text(l.signatures)),
      body: PageColumn(
        maxWidth: 760,
        child: ListView(
          padding: const EdgeInsets.all(16),
          children: [
            for (final a in accounts)
              Card.outlined(
                clipBehavior: Clip.antiAlias,
                child: Column(
                  children: [row(a), for (final x in a.aliases) row(a, x)],
                ),
              ),
            if (accounts.isEmpty) Text(l.composeNoAccounts),
          ],
        ),
      ),
    );
  }
}

enum _Replies { same, none, other }

class SignatureEditor extends ConsumerStatefulWidget {
  const SignatureEditor({super.key, required this.account, this.address});
  final Account account;

  /// Another address of the account.
  final String? address;

  @override
  ConsumerState<SignatureEditor> createState() => _SignatureEditorState();
}

class _SignatureEditorState extends ConsumerState<SignatureEditor> {
  late final MailSignature? _own = ref.read(
    signaturesProvider,
  )[signatureKey(widget.account, widget.address)];
  late final MailSignature _was =
      _own ??
      ref.read(signaturesProvider)[widget.account.id] ??
      const MailSignature();

  /// An address without one of its own.
  late bool _likeMain = widget.address != null && _own == null;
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
    final s = MailSignature(
      text: _text.text.trim(),
      reply: switch (_replies) {
        _Replies.same => null,
        _Replies.none => '',
        _Replies.other => _reply.text.trim(),
      },
    );
    if (_likeMain) {
      saveSignature(ref, widget.account, widget.address, null);
    } else if (_everywhere) {
      saveSignatureEverywhere(ref, accounts, s);
    } else {
      saveSignature(ref, widget.account, widget.address, s);
    }
    final toasts = context.toasts;
    final saved = context.l10n.signatureSaved;
    Navigator.of(context).pop();
    toasts.show(saved);
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final accounts = ref.watch(accountsProvider).value ?? const <Account>[];
    final many =
        accounts.length > 1 || accounts.any((a) => a.aliases.isNotEmpty);
    final example = fillSignature(
      _text.text,
      account: widget.account.copyWith(email: widget.address),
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
        title: Text(
          widget.address ?? widget.account.email,
          overflow: TextOverflow.ellipsis,
        ),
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
      body: PageColumn(
        maxWidth: 760,
        child: ListView(
          padding: const EdgeInsets.all(16),
          children: [
            if (widget.address != null)
              SwitchListTile(
                key: const Key('signature.likeMain'),
                contentPadding: EdgeInsets.zero,
                title: Text(l.signatureLikeMain(widget.account.email)),
                value: _likeMain,
                onChanged: (v) => setState(() => _likeMain = v),
              ),
            if (!_likeMain) ...[
              const SizedBox(height: 8),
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
          ],
        ),
      ),
    );
  }
}
