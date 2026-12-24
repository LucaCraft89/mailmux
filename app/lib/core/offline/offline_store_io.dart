import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:path_provider/path_provider.dart';

import 'offline_store.dart';

OfflineStore? createOfflineStore() => _FileStore();

class _FileStore implements OfflineStore {
  late final Future<Directory> _dir = _open();

  Future<Directory> _open() async {
    final base = await getApplicationCacheDirectory();
    return Directory('${base.path}${Platform.pathSeparator}mail')
        .create(recursive: true);
  }

  /// Keys are API paths; ids are UUIDs, so escaped names stay short.
  Future<File> _file(String key) async {
    final name = base64Url.encode(utf8.encode(key));
    return File('${(await _dir).path}${Platform.pathSeparator}$name');
  }

  @override
  Future<Uint8List?> read(String key) async {
    final f = await _file(key);
    return await f.exists() ? f.readAsBytes() : null;
  }

  @override
  Future<void> write(String key, Uint8List data) async {
    final f = await _file(key);
    // Whole or not at all: the app may be closed at any time.
    final part = File('${f.path}.part');
    await part.writeAsBytes(data);
    await part.rename(f.path);
  }

  @override
  Future<void> prune(int keep) async {
    final files = [
      await for (final f in (await _dir).list())
        if (f is File) (f, (await f.stat()).modified),
    ];
    if (files.length <= keep) return;
    files.sort((a, b) => a.$2.compareTo(b.$2));
    for (final (f, _) in files.take(files.length - keep)) {
      await f.delete();
    }
  }

  @override
  Future<void> clear() async {
    await for (final f in (await _dir).list()) {
      await f.delete();
    }
  }
}
