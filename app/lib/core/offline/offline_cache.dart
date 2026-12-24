import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../features/theme/theme_controller.dart';
import 'letters.dart';
import 'offline_store.dart';
import 'pending_actions.dart';

final offlineStoreProvider = Provider<OfflineStore?>(
  (ref) => OfflineStore.platform(),
);

final offlineCacheProvider = Provider<OfflineCache>((ref) {
  final sp = ref.read(sharedPreferencesProvider);
  return OfflineCache(
    ref.watch(offlineStoreProvider),
    enabled: ref.read(offlineMailProvider),
    pending: PendingActions(
      saved: sp.getString(_pendingKey),
      save: (s) =>
          s == null ? sp.remove(_pendingKey) : sp.setString(_pendingKey, s),
    ),
    letters: Letters(
      saved: [
        for (final k in sp.getKeys())
          if (k.startsWith(_letterKey)) ?sp.getString(k),
      ],
      save: (id, s) => s == null
          ? sp.remove('$_letterKey$id')
          : sp.setString('$_letterKey$id', s),
    ),
  );
});

/// Letters not in a composer now, newest first.
final lettersProvider = NotifierProvider<_LettersList, List<Letter>>(
  _LettersList.new,
);

class _LettersList extends Notifier<List<Letter>> {
  @override
  List<Letter> build() {
    final letters = ref.watch(offlineCacheProvider).letters;
    void changed() => ref.invalidateSelf();
    letters.addListener(changed);
    ref.onDispose(() => letters.removeListener(changed));
    return [
      for (final l in letters.all)
        if (!letters.isOpen(l.id)) l,
    ];
  }
}

const _letterKey = 'offline_letter.';

const _pendingKey = 'offline_pending';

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
  OfflineCache(
    this._store, {
    this.enabled = true,
    PendingActions? pending,
    Letters? letters,
  }) : pending = pending ?? PendingActions(),
       letters = letters ?? Letters();

  static const maxEntries = 2000;
  static const _maxBytes = 3 << 20;
  static const _pruneEvery = 100;

  final OfflineStore? _store;
  bool enabled;

  /// Changes to send when the server is back.
  final PendingActions pending;

  /// Drafts and messages the server does not have yet.
  final Letters letters;

  /// The last request got no answer: don't wait long for the next one.
  bool serverDown = false;

  /// The server's time when it last listed mail: what this device can know.
  Future<String?> asOf() async {
    if (_asOf != null) return _asOf;
    final kept = await read(_asOfKey);
    return kept == null ? null : _asOf ??= utf8.decode(kept);
  }

  void setAsOf(String time) {
    if (time == _asOf) return;
    _asOf = time;
    unawaited(write(_asOfKey, utf8.encode(time), _epoch));
  }

  static const _asOfKey = 'as_of';
  String? _asOf;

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

  /// The session ended: only what the user wrote stays, for when they are
  /// back.
  Future<void> forget() {
    pending.clear();
    return clear();
  }

  Future<void> clear() async {
    _epoch++;
    _asOf = null;
    try {
      await _store?.clear();
    } catch (_) {}
  }
}
