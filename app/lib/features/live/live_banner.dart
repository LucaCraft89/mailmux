import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../core/offline/offline_cache.dart';
import '../../l10n/l10n.dart';
import 'live_events.dart';

/// The admin closed the warning about little disk space; a full disk shows
/// again.
final _lowDiskClosedProvider = NotifierProvider<_LowDiskClosed, bool>(
  _LowDiskClosed.new,
);

class _LowDiskClosed extends Notifier<bool> {
  @override
  bool build() {
    ref.watch(liveEventsProvider.select((s) => s.disk.level));
    return false;
  }

  void close() => state = true;
}

String _offline(AppLocalizations l, OfflineCache c) => [
  l.bannerOffline,
  if (c.letters.waiting > 0) l.lettersWaiting(c.letters.waiting),
  if (c.pending.length > 0) l.changesWaiting(c.pending.length),
].join(' ');

String _space(int mb) =>
    mb < 1000 ? '$mb MB' : '${(mb / 1024).toStringAsFixed(1)} GB';

/// "Server going down" / "server unreachable" / "disk full" banner above the
/// panes.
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
        content: ListenableBuilder(
          listenable: Listenable.merge([
            ref.watch(offlineCacheProvider).pending,
            ref.watch(offlineCacheProvider).letters,
          ]),
          builder: (context, _) => Text(
            ref.watch(offlineMailProvider) &&
                    ref.watch(offlineCacheProvider).active
                ? _offline(l, ref.read(offlineCacheProvider))
                : l.bannerUnreachable,
            style: TextStyle(color: cs.onErrorContainer),
          ),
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
    } else if (s.disk.level == DiskLevel.full) {
      banner = MaterialBanner(
        key: const Key('banner.diskFull'),
        backgroundColor: cs.errorContainer,
        leading: Icon(Icons.storage, color: cs.onErrorContainer),
        content: Text(
          s.disk.freeMb > 0
              ? l.diskFullAdmin(_space(s.disk.freeMb))
              : l.diskFull,
          style: TextStyle(color: cs.onErrorContainer),
        ),
        actions: const [SizedBox.shrink()],
      );
    } else if (s.disk.level == DiskLevel.low &&
        !ref.watch(_lowDiskClosedProvider)) {
      banner = MaterialBanner(
        key: const Key('banner.diskLow'),
        backgroundColor: cs.tertiaryContainer,
        leading: Icon(Icons.storage, color: cs.onTertiaryContainer),
        content: Text(
          l.diskLow(_space(s.disk.freeMb)),
          style: TextStyle(color: cs.onTertiaryContainer),
        ),
        actions: [
          TextButton(
            onPressed: () => ref.read(_lowDiskClosedProvider.notifier).close(),
            child: Text(l.close),
          ),
        ],
      );
    }
    return AnimatedSize(
      duration: const Duration(milliseconds: 250),
      child: banner ?? const SizedBox(width: double.infinity),
    );
  }
}
