import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../l10n/l10n.dart';
import '../theme/theme_settings.dart';

/// Above a mail server's notice that it could not deliver a message: who did
/// not get it, and why.
class BounceCard extends StatefulWidget {
  const BounceCard({super.key, required this.bounce, this.onSendAgain});
  final Bounce bounce;

  /// Sends the message again, to those who did not get it. Null when the
  /// message is not here.
  final void Function(List<String> to)? onSendAgain;

  @override
  State<BounceCard> createState() => _BounceCardState();
}

class _BounceCardState extends State<BounceCard> {
  bool _details = false;

  String _why(AppLocalizations l, String reason) => switch (reason) {
    'address' => l.bounceAddress,
    'domain' => l.bounceDomain,
    'full' => l.bounceFull,
    'disabled' => l.bounceDisabled,
    'size' => l.bounceSize,
    'refused' => l.bounceRefused,
    'unreachable' => l.bounceUnreachable,
    _ => l.bounceOther,
  };

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final cs = t.colorScheme;
    final all = widget.bounce.recipients;
    final failed = [
      for (final r in all)
        if (!r.delayed) r.address,
    ];
    final bad = failed.isNotEmpty;
    final fg = bad ? cs.onErrorContainer : cs.onSurface;
    final small = t.textTheme.bodySmall?.copyWith(color: fg);
    final flat = TextButton.styleFrom(
      foregroundColor: fg,
      padding: EdgeInsets.zero,
      visualDensity: VisualDensity.compact,
    );
    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: Material(
        key: const Key('bounce'),
        color: bad ? cs.errorContainer : cs.surfaceContainerHigh,
        borderRadius: Corners.of(context, 12),
        child: Padding(
          padding: const EdgeInsets.all(12),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(
                bad ? Icons.error_outline : Icons.schedule,
                size: 22,
                color: fg,
              ),
              const SizedBox(width: 10),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      bad ? l.bounceFailed : l.bounceDelayed,
                      style: t.textTheme.titleSmall?.copyWith(color: fg),
                    ),
                    for (final r in all) ...[
                      const SizedBox(height: 6),
                      SelectableText(
                        r.address,
                        style: t.textTheme.bodyMedium?.copyWith(
                          color: fg,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                      Text(
                        bad && r.delayed ? l.bounceDelayed : _why(l, r.reason),
                        style: t.textTheme.bodyMedium?.copyWith(color: fg),
                      ),
                      if (_details && r.detail != null)
                        SelectableText(r.detail!, style: small),
                    ],
                    const SizedBox(height: 4),
                    Wrap(
                      spacing: 20,
                      children: [
                        if (widget.onSendAgain case final again? when bad)
                          TextButton.icon(
                            key: const Key('bounce.again'),
                            style: flat,
                            onPressed: () => again(failed),
                            icon: const Icon(Icons.replay, size: 18),
                            label: Text(l.sendAgain),
                          ),
                        if (!_details && all.any((r) => r.detail != null))
                          TextButton(
                            key: const Key('bounce.details'),
                            style: flat,
                            onPressed: () => setState(() => _details = true),
                            child: Text(l.bounceDetails),
                          ),
                      ],
                    ),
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
