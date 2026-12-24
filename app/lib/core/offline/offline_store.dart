import 'dart:typed_data';

import 'offline_store_io.dart'
    if (dart.library.js_interop) 'offline_store_web.dart'
    as impl;

/// Saved answers of the server, by key, on this device.
///
/// * Web: the browser's Cache Storage (not on plain-HTTP origins).
/// * Android / Windows: files in the app's cache folder, which device
///   backups leave out and the system may empty when space is short.
///
/// Not encrypted by Mailmux: see the trade-off note on `CredentialStore`.
abstract class OfflineStore {
  Future<Uint8List?> read(String key);

  /// Saves [data] as the newest entry.
  Future<void> write(String key, Uint8List data);

  /// Drops the oldest entries beyond [keep].
  Future<void> prune(int keep);
  Future<void> clear();

  static OfflineStore? platform() => impl.createOfflineStore();
}

class MemoryOfflineStore implements OfflineStore {
  final values = <String, Uint8List>{};

  @override
  Future<Uint8List?> read(String key) async => values[key];

  @override
  Future<void> write(String key, Uint8List data) async {
    values.remove(key);
    values[key] = data;
  }

  @override
  Future<void> prune(int keep) async {
    while (values.length > keep) {
      values.remove(values.keys.first);
    }
  }

  @override
  Future<void> clear() async => values.clear();
}
