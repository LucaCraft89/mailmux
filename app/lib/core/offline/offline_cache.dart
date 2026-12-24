import 'dart:typed_data';

import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../features/theme/theme_controller.dart';
import 'offline_store.dart';

final offlineStoreProvider = Provider<OfflineStore?>(
  (ref) => OfflineStore.platform(),
);

final offlineCacheProvider = Provider<OfflineCache>(
  (ref) => OfflineCache(
    ref.watch(offlineStoreProvider),
    enabled: ref.read(offlineMailProvider),
  ),
);

/// "Keep recent mail on this device", a setting of the device.
final offlineMailProvider = NotifierProvider<OfflineMailController, bool>(
  OfflineMailController.new,
);

class OfflineMailController extends Notifier<bool> {
  static const _key = 'offline_mail';

  @override
  bool build() => ref.read(sharedPreferencesProvider).getBool(_key) ?? true;

  Future<void> set(bool on) async {
    state = on;
    final cache = ref.read(offlineCacheProvider)..enabled = on;
    await ref.read(sharedPreferencesProvider).setBool(_key, on);
    if (!on) await cache.clear();
  }
}

/// What the API client keeps to answer from when the server is away. Never
/// throws: without storage there is simply nothing saved.
class OfflineCache {
  OfflineCache(this._store, {this.enabled = true});

  static const maxEntries = 2000;
  static const _maxBytes = 3 << 20;
  static const _pruneEvery = 100;

  final OfflineStore? _store;
  bool enabled;

  /// The last request got no answer: don't wait long for the next one.
  bool serverDown = false;

  int _epoch = 0;
  int _written = 0;

  bool get active => enabled && _store != null;

  /// Changes when everything is forgotten. An answer asked for before that
  /// must not be saved after it.
  int get epoch => _epoch;

  /// The key for a GET whose answer is worth keeping, or null.
  static String? keyFor(String path, Map<String, String?>? query) {
    final q = {
      for (final e in (query ?? const <String, String?>{}).entries)
        if (e.value != null) e.key: e.value!,
    };
    switch (path) {
      case '/auth/me' ||
          '/accounts' ||
          '/account-groups' ||
          '/mailboxes' ||
          '/labels' ||
          '/unread':
        break;
      case '/drafts':
        if (q.isNotEmpty) return null;
      case '/threads':
        if (q.containsKey('before')) return null;
        // However many rows were asked for, it is the top of the same list.
        q.remove('limit');
      default:
        if (!path.startsWith('/threads/') && !path.startsWith('/messages/') ||
            path.split('/').length != 3) {
          return null;
        }
    }
    final keys = q.keys.toList()..sort();
    return [path, for (final k in keys) '$k=${q[k]}'].join('&');
  }

  Future<Uint8List?> read(String key) async {
    if (!active) return null;
    try {
      return await _store!.read(key);
    } catch (_) {
      return null;
    }
  }

  Future<void> write(String key, Uint8List data, int epoch) async {
    if (!active || epoch != _epoch || data.length > _maxBytes) return;
    try {
      await _store!.write(key, data);
      // Forgotten while it was being written.
      if (epoch != _epoch) return await _store.clear();
      if (++_written % _pruneEvery == 0) await _store.prune(maxEntries);
    } catch (_) {
      // No space, or a private window: nothing is saved.
    }
  }

  Future<void> clear() async {
    _epoch++;
    try {
      await _store?.clear();
    } catch (_) {}
  }
}
