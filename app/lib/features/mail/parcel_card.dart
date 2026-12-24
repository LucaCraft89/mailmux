import 'package:material_ui/material_ui.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../theme/theme_settings.dart';

/// Parcels a message tells about, each with the way to the carrier's site.
class ParcelCard extends StatelessWidget {
  const ParcelCard({super.key, required this.parcels});
  final List<Parcel> parcels;

  Future<void> _track(BuildContext context, Parcel p) async {
    final failed = context.l10n.errorUnexpected;
    final toasts = context.toasts;
    final ok = await launchUrl(p.url, mode: LaunchMode.externalApplication);
    if (!ok) toasts.error(failed);
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: Material(
        key: const Key('parcels'),
        color: cs.surfaceContainerHigh,
        borderRadius: Corners.of(context, 12),
        child: Padding(
          padding: const EdgeInsets.fromLTRB(12, 8, 4, 8),
          child: Column(
            children: [
              for (final p in parcels)
                Row(
                  children: [
                    Icon(Icons.local_shipping_outlined, color: cs.onSurface),
                    const SizedBox(width: 12),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            l.parcelWith(p.carrier),
                            style: theme.textTheme.titleSmall,
                          ),
                          SelectableText(
                            p.number,
                            style: theme.textTheme.bodySmall?.copyWith(
                              color: cs.onSurfaceVariant,
                            ),
                          ),
                        ],
                      ),
                    ),
                    TextButton(
                      key: Key('parcel.${p.number}'),
                      onPressed: () => _track(context, p),
                      child: Text(l.parcelTrack),
                    ),
                  ],
                ),
            ],
          ),
        ),
      ),
    );
  }
}
