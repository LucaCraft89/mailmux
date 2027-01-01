import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../l10n/l10n.dart';
import '../theme/theme_settings.dart';

/// One reason of a trust badge, in the user's language.
String trustReasonText(AppLocalizations l, TrustReason r) {
  final d = r.detail ?? '';
  return switch (r.code) {
    'dmarc_pass' => l.trustReasonDmarcPass(d),
    'dkim_verified' => l.trustReasonDkimVerified(d),
    'certified' => l.trustReasonCertified(d),
    'dmarc_fail' => l.trustReasonDmarcFail(d),
    'auth_fail' => l.trustReasonAuthFail(d),
    'name_address_mismatch' => l.trustReasonNameAddressMismatch(d),
    'your_name_other_address' => l.trustReasonYourNameOtherAddress(d),
    'known_name_new_address' => l.trustReasonKnownNameNewAddress(d),
    'lookalike_domain' => l.trustReasonLookalikeDomain(d),
    'international_domain' => l.trustReasonInternationalDomain(d),
    'reply_to_differs' => l.trustReasonReplyToDiffers(d),
    'ip_link' => l.trustReasonIpLink(d),
    'shortened_link' => l.trustReasonShortenedLink(d),
    'link_text_mismatch' => l.trustReasonLinkTextMismatch(d),
    'risky_attachment' => l.trustReasonRiskyAttachment(d),
    'double_extension' => l.trustReasonDoubleExtension(d),
    'from_you' => l.trustReasonFromYou,
    'known_correspondent' => l.trustReasonKnownCorrespondent,
    'first_time_sender' => l.trustReasonFirstTimeSender,
    _ => d.isEmpty ? r.code : '${r.code}: $d',
  };
}

String trustTitle(AppLocalizations l, String level) => switch (level) {
  'suspicious' => l.trustSuspicious,
  'caution' => l.trustCaution,
  'trusted' => l.trustTrusted,
  _ => l.trustNormal,
};

IconData trustIcon(String level) => switch (level) {
  'suspicious' => Icons.gpp_bad_outlined,
  'caution' => Icons.warning_amber_rounded,
  'trusted' => Icons.verified_user_outlined,
  _ => Icons.shield_outlined,
};

/// Above a message's body: a banner for suspicious and caution mail, a
/// small line for trusted senders, nothing for ordinary mail. The reasons
/// are one tap away.
class TrustBanner extends StatelessWidget {
  const TrustBanner({super.key, required this.trust, required this.messageId});
  final Trust trust;
  final String messageId;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final cs = t.colorScheme;
    final level = trust.level;
    if (level == 'normal') return const SizedBox.shrink();
    if (level == 'trusted') {
      return Align(
        alignment: AlignmentDirectional.centerStart,
        child: Padding(
          padding: const EdgeInsets.only(bottom: 8),
          child: TextButton.icon(
            key: Key('trust.$messageId'),
            style: TextButton.styleFrom(
              visualDensity: VisualDensity.compact,
              foregroundColor: cs.primary,
            ),
            onPressed: () => showTrustReasons(context, trust),
            icon: Icon(trustIcon(level), size: 18),
            label: Text(l.trustTrusted),
          ),
        ),
      );
    }
    final bad = level == 'suspicious';
    final bg = bad ? cs.errorContainer : cs.tertiaryContainer;
    final fg = bad ? cs.onErrorContainer : cs.onTertiaryContainer;
    final warnings = trust.reasons.where((r) => r.weight < 0).toList();
    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: Material(
        key: Key('trust.$messageId'),
        color: bg,
        borderRadius: Corners.of(context, 12),
        child: InkWell(
          borderRadius: Corners.of(context, 12),
          onTap: () => showTrustReasons(context, trust),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(12, 10, 8, 10),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Icon(trustIcon(level), color: fg, size: 22),
                const SizedBox(width: 10),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        trustTitle(l, level),
                        style: t.textTheme.titleSmall?.copyWith(color: fg),
                      ),
                      if (warnings.isNotEmpty) ...[
                        const SizedBox(height: 2),
                        Text(
                          trustReasonText(l, warnings.first),
                          style: t.textTheme.bodySmall?.copyWith(color: fg),
                        ),
                      ],
                    ],
                  ),
                ),
                TextButton(
                  style: TextButton.styleFrom(
                    foregroundColor: fg,
                    visualDensity: VisualDensity.compact,
                  ),
                  onPressed: () => showTrustReasons(context, trust),
                  child: Text(l.trustWhy),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

Future<void> showTrustReasons(BuildContext context, Trust trust) {
  final l = context.l10n;
  return showModalBottomSheet<void>(
    context: context,
    showDragHandle: true,
    builder: (context) {
      final t = Theme.of(context);
      final cs = t.colorScheme;
      return SafeArea(
        child: ListView(
          key: const Key('trust.sheet'),
          shrinkWrap: true,
          padding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
          children: [
            ListTile(
              contentPadding: EdgeInsets.zero,
              leading: Icon(trustIcon(trust.level)),
              title: Text(trustTitle(l, trust.level)),
              subtitle: Text(l.trustSheetTitle),
            ),
            if (trust.reasons.isEmpty)
              Padding(
                padding: const EdgeInsets.symmetric(vertical: 8),
                child: Text(l.trustNoReasons),
              ),
            for (final r in trust.reasons)
              ListTile(
                contentPadding: EdgeInsets.zero,
                dense: true,
                leading: Icon(
                  r.weight < 0
                      ? Icons.error_outline
                      : Icons.check_circle_outline,
                  color: r.weight <= -3
                      ? cs.error
                      : r.weight < 0
                      ? cs.tertiary
                      : cs.primary,
                ),
                title: Text(trustReasonText(l, r)),
              ),
          ],
        ),
      );
    },
  );
}
