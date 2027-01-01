import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../l10n/l10n.dart';
import '../theme/theme_settings.dart';
import 'attachments.dart';

/// Above Italian certified mail (PEC), and above the receipts for it.
class CertifiedCard extends StatefulWidget {
  const CertifiedCard({
    super.key,
    required this.certified,
    required this.messageId,
    required this.envelope,
    required this.scanned,
    this.signature,
  });

  final CertifiedMail certified;
  final String messageId;

  /// The files around the message, among them the message itself.
  final List<AttachmentInfo> envelope;
  final bool scanned;

  /// Shown with the envelope.
  final Widget? signature;

  @override
  State<CertifiedCard> createState() => _CertifiedCardState();
}

class _CertifiedCardState extends State<CertifiedCard> {
  bool _open = false;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final cs = t.colorScheme;
    final c = widget.certified;
    final (icon, title) = switch (c.kind) {
      'message' when !c.verified => (Icons.gpp_maybe_outlined, l.pecClaimed),
      'message' => (Icons.verified_user_outlined, l.pecMessage),
      'ordinary' => (Icons.mark_email_unread_outlined, l.pecOrdinary),
      'accepted' => (Icons.check, l.pecAccepted),
      'not_accepted' => (Icons.error_outline, l.pecNotAccepted),
      'delivered' => (Icons.done_all, l.pecDelivered),
      'not_delivered' => (Icons.error_outline, l.pecNotDelivered),
      'late' => (Icons.schedule, l.pecLate),
      'taken_over' => (Icons.sync_alt, l.pecTakenOver),
      'virus' => (Icons.bug_report_outlined, l.pecVirus),
      _ => (Icons.receipt_long_outlined, l.pecReceipt),
    };
    final bad = const {
      'not_accepted',
      'not_delivered',
      'virus',
    }.contains(c.kind);
    final fg = bad ? cs.onErrorContainer : cs.onSurface;
    final small = t.textTheme.bodySmall?.copyWith(
      color: bad ? cs.onErrorContainer : cs.onSurfaceVariant,
    );
    return Padding(
      key: Key('certified.${widget.messageId}'),
      padding: const EdgeInsets.only(bottom: 8),
      child: Material(
        color: bad ? cs.errorContainer : cs.surfaceContainerHigh,
        borderRadius: Corners.of(context, 12),
        child: Padding(
          padding: const EdgeInsets.all(12),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(icon, size: 22, color: bad || !c.verified ? fg : cs.primary),
              const SizedBox(width: 10),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  spacing: 2,
                  children: [
                    Text(
                      title,
                      style: t.textTheme.titleSmall?.copyWith(color: fg),
                    ),
                    Text(
                      c.verified ? l.pecVerified : l.pecUnverified,
                      style: small,
                    ),
                    if (c.hasInside) ...[
                      TextButton(
                        key: const Key('certified.envelope'),
                        style: TextButton.styleFrom(
                          padding: EdgeInsets.zero,
                          visualDensity: VisualDensity.compact,
                        ),
                        onPressed: () => setState(() => _open = !_open),
                        child: Text(
                          _open ? l.pecHideEnvelope : l.pecShowEnvelope,
                        ),
                      ),
                      if (_open) ...[
                        SelectableText(c.note, style: small),
                        ?widget.signature,
                        const SizedBox(height: 8),
                        AttachmentChips(
                          messageId: widget.messageId,
                          files: widget.envelope,
                          scanned: widget.scanned,
                        ),
                      ],
                    ],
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
