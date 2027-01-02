import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../settings/pgp_keys.dart';
import '../theme/theme_settings.dart';
import 'mail_controllers.dart';

String _title(AppLocalizations l, MessageSignature s, String from) =>
    switch (s.status) {
      'valid' => l.signedBy(from),
      'other_address' => l.signedByOther(
        s.addresses.isEmpty ? '?' : s.addresses.first,
      ),
      'unknown_signer' => l.signedUnknown,
      'expired' => s.openPgp ? l.signedExpiredKey : l.signedExpired,
      'revoked' => l.signedRevoked,
      'no_key' => l.signedNoKey,
      'changed' => l.signedChanged,
      'encrypted' => l.encryptedMail,
      _ => l.signedUnsupported,
    };

String _meaning(AppLocalizations l, MessageSignature s) => switch (s.status) {
  'valid' => s.openPgp ? l.signedValidPgpHelp : l.signedValidHelp,
  'other_address' => l.signedByOtherHelp,
  'unknown_signer' => l.signedUnknownHelp,
  'expired' => l.signedExpiredHelp,
  'revoked' => l.signedRevokedHelp,
  'no_key' => l.signedNoKeyHelp,
  'changed' => l.signedChangedHelp,
  _ => l.signedUnsupportedHelp,
};

/// Why an encrypted message stays closed.
String _closed(AppLocalizations l, MessageSignature s, MailEncryption? e) =>
    switch (e?.status) {
      _ when !s.openPgp => l.encryptedSmime,
      'unprotected' => l.encryptedUnprotected,
      'damaged' => l.encryptedDamaged,
      _ => l.encryptedNoKey,
    };

/// Above a message that came encrypted and was opened with the user's key.
class EncryptionLine extends StatelessWidget {
  const EncryptionLine({super.key, this.subject});
  final String? subject;

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 8,
        children: [
          Row(
            key: const Key('encryption.opened'),
            children: [
              const SizedBox(width: 12),
              Icon(Icons.lock_open, size: 18, color: t.colorScheme.primary),
              const SizedBox(width: 8),
              Flexible(
                child: Text(
                  context.l10n.encryptedOpened,
                  style: t.textTheme.labelLarge?.copyWith(
                    color: t.colorScheme.primary,
                  ),
                ),
              ),
            ],
          ),
          if (subject case final s?)
            SelectableText(s, style: t.textTheme.titleMedium),
        ],
      ),
    );
  }
}

/// Above a message's body: whether its S/MIME or OpenPGP signature holds.
/// A small line, or a banner when the reader should look twice.
class SignatureLine extends ConsumerStatefulWidget {
  const SignatureLine({
    super.key,
    required this.signature,
    required this.messageId,
    required this.from,
    this.encryption,
  });
  final MessageSignature signature;
  final MailEncryption? encryption;
  final String messageId;

  /// The message's From address.
  final String from;

  @override
  ConsumerState<SignatureLine> createState() => _SignatureLineState();
}

class _SignatureLineState extends ConsumerState<SignatureLine> {
  bool _busy = false;

  Future<void> _findKey() async {
    if (_busy) return;
    final l = context.l10n;
    final toasts = context.toasts;
    setState(() => _busy = true);
    try {
      final api = ref.read(apiProvider);
      final (:found, :status, :enclosed) = await api.findSigningKey(
        widget.messageId,
      );
      if (enclosed != null) {
        if (!mounted) return;
        final ok = await showDialog<bool>(
          context: context,
          builder: (_) => _EnclosedKey(from: widget.from, key_: enclosed),
        );
        if (ok == true) {
          await api.findSigningKey(widget.messageId, accept: enclosed);
        }
      } else if (!found) {
        toasts.show(l.signedKeyNotFound(widget.from));
      } else if (status == 'no_key') {
        toasts.show(l.signedOtherKey(widget.from));
      }
      if (mounted) ref.invalidate(messageBodyProvider(widget.messageId));
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _details() async {
    final find = await showModalBottomSheet<bool>(
      context: context,
      showDragHandle: true,
      builder: (_) => _SignatureSheet(
        signature: widget.signature,
        encryption: widget.encryption,
        from: widget.from,
      ),
    );
    if (find == true && mounted) await _findKey();
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final cs = t.colorScheme;
    final s = widget.signature;
    final id = widget.messageId;
    final title = _title(l, s, widget.from);
    final key = Key('signature.$id');
    final find = s.status == 'no_key'
        ? TextButton(
            key: Key('signature.find.$id'),
            style: TextButton.styleFrom(visualDensity: VisualDensity.compact),
            onPressed: _busy ? null : _findKey,
            child: Text(l.signedFindKey),
          )
        : null;
    final closed = s.status == 'encrypted';
    if (!s.warns && !closed) {
      return Padding(
        padding: const EdgeInsets.only(bottom: 8),
        child: Wrap(
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            TextButton.icon(
              key: key,
              style: TextButton.styleFrom(
                visualDensity: VisualDensity.compact,
                foregroundColor: s.status == 'valid'
                    ? cs.primary
                    : cs.onSurfaceVariant,
              ),
              onPressed: _details,
              icon: Icon(
                s.status == 'valid'
                    ? Icons.workspace_premium_outlined
                    : Icons.draw_outlined,
                size: 18,
              ),
              label: Text(title),
            ),
            ?find,
          ],
        ),
      );
    }
    final bg = s.warns ? cs.tertiaryContainer : cs.surfaceContainerHigh;
    final fg = s.warns ? cs.onTertiaryContainer : cs.onSurface;
    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: Material(
        key: key,
        color: bg,
        borderRadius: Corners.of(context, 12),
        child: InkWell(
          borderRadius: Corners.of(context, 12),
          onTap: _details,
          child: Padding(
            padding: const EdgeInsets.all(12),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Icon(
                  s.warns ? Icons.warning_amber_rounded : Icons.lock_outline,
                  color: fg,
                  size: 22,
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        title,
                        style: t.textTheme.titleSmall?.copyWith(color: fg),
                      ),
                      const SizedBox(height: 2),
                      Text(
                        closed
                            ? _closed(l, s, widget.encryption)
                            : _meaning(l, s),
                        style: t.textTheme.bodySmall?.copyWith(color: fg),
                      ),
                      if (closed && widget.encryption?.status == 'no_key')
                        TextButton(
                          key: Key('encryption.key.$id'),
                          onPressed: () => Navigator.of(context).push(
                            MaterialPageRoute<void>(
                              builder: (_) => const PgpKeysScreen(),
                            ),
                          ),
                          child: Text(l.pgpImport),
                        ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// The key came with the message itself: for the user to believe or not.
class _EnclosedKey extends StatelessWidget {
  const _EnclosedKey({required this.from, required this.key_});
  final String from;
  final String key_;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    return AlertDialog(
      scrollable: true,
      title: Text(l.enclosedKeyTitle),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 12,
        children: [
          Text(l.enclosedKeyBody(from)),
          SelectableText(
            spacedKey(key_),
            style: Theme.of(context).textTheme.bodySmall,
          ),
        ],
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context, false),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('signature.accept'),
          onPressed: () => Navigator.pop(context, true),
          child: Text(l.enclosedKeyUse),
        ),
      ],
    );
  }
}

/// What the signature says, and what it does not.
class _SignatureSheet extends StatelessWidget {
  const _SignatureSheet({
    required this.signature,
    required this.encryption,
    required this.from,
  });
  final MessageSignature signature;
  final MailEncryption? encryption;
  final String from;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final locale = Localizations.localeOf(context).toLanguageTag();
    final s = signature;
    final signed = s.status != 'encrypted';
    Widget fact(String label, String value) => ListTile(
      contentPadding: EdgeInsets.zero,
      dense: true,
      title: Text(label),
      subtitle: SelectableText(value),
    );
    return SafeArea(
      child: ListView(
        key: const Key('signature.sheet'),
        shrinkWrap: true,
        padding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
        children: [
          ListTile(
            contentPadding: EdgeInsets.zero,
            title: Text(_title(l, s, from)),
            subtitle: Text(signed ? _meaning(l, s) : _closed(l, s, encryption)),
          ),
          if (s.name case final name?) fact(l.signedName, name),
          if (s.addresses.isNotEmpty)
            fact(l.signedAddresses, s.addresses.join(', ')),
          if (s.issuer case final issuer?) fact(l.signedIssuer, issuer),
          if (s.key case final key?) fact(l.signedKey, spacedKey(key)),
          if (s.keySource case final source?)
            fact(l.signedKeySource, switch (source) {
              'domain' => l.signedKeyFromDomain(from.split('@').last),
              'user' || 'earlier' => l.signedKeyGiven,
              'own' => l.signedKeyOwn,
              _ => 'keys.openpgp.org',
            }),
          if (s.signedAt case final at?)
            fact(l.signedWhen, formatFullDate(at, locale: locale)),
          if (signed)
            ListTile(
              contentPadding: EdgeInsets.zero,
              dense: true,
              leading: const Icon(Icons.info_outline),
              title: Text(l.signedCovers),
            ),
          if (signed && s.openPgp && s.status != 'valid')
            Align(
              alignment: AlignmentDirectional.centerStart,
              child: TextButton(
                key: const Key('signature.sheet.find'),
                onPressed: () => Navigator.of(context).pop(true),
                child: Text(l.signedFindKey),
              ),
            ),
        ],
      ),
    );
  }
}

/// A fingerprint in groups of four, to compare by eye.
String spacedKey(String key) =>
    RegExp('.{1,4}').allMatches(key).map((m) => m[0]).join(' ');
