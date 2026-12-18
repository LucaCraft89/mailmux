import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../l10n/l10n.dart';
import 'live_events.dart';

/// "Server going down" / "server unreachable" banner above the panes.
class LiveBanner extends ConsumerWidget {
  const LiveBanner({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final s = ref.watch(liveEventsProvider);
    final cs = Theme.of(context).colorScheme;
    Widget? banner;
    if (s.unreachable) {
      banner = MaterialBanner(
        key: const Key('banner.unreachable'),
        backgroundColor: cs.errorContainer,
        leading: Icon(Icons.cloud_off, color: cs.onErrorContainer),
        content: Text(
          l.bannerUnreachable,
          style: TextStyle(color: cs.onErrorContainer),
        ),
        actions: [
          TextButton(
            onPressed: () => ref.read(liveEventsProvider.notifier).retryNow(),
            child: Text(l.retry),
          ),
        ],
      );
    } else if (s.goingDown) {
      banner = MaterialBanner(
        key: const Key('banner.goingDown'),
        backgroundColor: cs.tertiaryContainer,
        leading: Icon(Icons.power_settings_new, color: cs.onTertiaryContainer),
        content: Text(
          l.bannerGoingDown,
          style: TextStyle(color: cs.onTertiaryContainer),
        ),
        actions: const [SizedBox.shrink()],
      );
    }
    return AnimatedSize(
      duration: const Duration(milliseconds: 250),
      child: banner ?? const SizedBox(width: double.infinity),
    );
  }
}
