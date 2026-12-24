import 'dart:js_interop';
import 'dart:js_interop_unsafe';
import 'dart:typed_data';

import 'package:web/web.dart' as web;

import 'offline_store.dart';

/// Null where the browser has no Cache Storage (plain HTTP).
OfflineStore? createOfflineStore() =>
    web.window.isSecureContext && web.window.has('caches')
    ? _CacheStore()
    : null;

class _CacheStore implements OfflineStore {
  static const _name = 'mailmux-mail';

  Future<web.Cache> get _cache => web.window.caches.open(_name).toDart;

  /// Cache Storage wants URLs; nothing is ever fetched from these.
  JSString _url(String key) => '/offline/${Uri.encodeComponent(key)}'.toJS;

  @override
  Future<Uint8List?> read(String key) async {
    final r = await (await _cache).match(_url(key)).toDart;
    if (r == null) return null;
    return (await r.arrayBuffer().toDart).toDart.asUint8List();
  }

  @override
  Future<void> write(String key, Uint8List data) async {
    await (await _cache).put(_url(key), web.Response(data.toJS)).toDart;
  }

  @override
  Future<void> prune(int keep) async {
    final cache = await _cache;
    // Oldest first: saving an entry again moves it to the end.
    final keys = (await cache.keys().toDart).toDart;
    for (var i = 0; i < keys.length - keep; i++) {
      await cache.delete(keys[i]).toDart;
    }
  }

  @override
  Future<void> clear() async {
    await web.window.caches.delete(_name).toDart;
  }
}
