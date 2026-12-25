import 'dart:convert';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:path_provider/path_provider.dart';

import 'credential_store.dart';

CredentialStore createCredentialStore() =>
    Platform.isLinux ? _LinuxCredentialStore() : const _SecureCredentialStore();

class _SecureCredentialStore implements CredentialStore {
  const _SecureCredentialStore();
  static const _storage = FlutterSecureStorage();

  @override
  Future<String?> read(String key) => _storage.read(key: key);

  @override
  Future<void> write(String key, String value) =>
      _storage.write(key: key, value: value);

  @override
  Future<void> delete(String key) => _storage.delete(key: key);
}

/// The desktop's keyring (GNOME Keyring, KWallet, KeePassXC), through
/// `linux/runner/secrets.cc`. A desktop
/// without one keeps the sign-in in a file that only the user can read.
class _LinuxCredentialStore implements CredentialStore {
  static const _keyring = MethodChannel('mailmux/secrets');
  bool _noKeyring = false;

  Future<T> _or<T>(
    Future<T> Function() keyring,
    Future<T> Function(File file, Map<String, String> all) own,
  ) async {
    if (!_noKeyring) {
      try {
        return await keyring();
      } on PlatformException {
        _noKeyring = true;
      }
    }
    final dir = await getApplicationSupportDirectory();
    final file = File('${dir.path}/credentials.json');
    var all = <String, String>{};
    if (await file.exists()) {
      try {
        all = (jsonDecode(await file.readAsString()) as Map).cast();
      } on FormatException {
        // Cut short by a crash: sign in again.
      }
    }
    return own(file, all);
  }

  static Future<void> _save(File file, Map<String, String> all) async {
    await file.parent.create(recursive: true);
    // Closed to others before anything is in it.
    final next = File('${file.path}.new');
    await next.writeAsString('');
    await Process.run('chmod', ['600', next.path]);
    await next.writeAsString(jsonEncode(all), flush: true);
    await next.rename(file.path);
  }

  @override
  Future<String?> read(String key) => _or(
    () => _keyring.invokeMethod<String>('read', {'key': key}),
    (_, all) async => all[key],
  );

  @override
  Future<void> write(String key, String value) => _or(
    () => _keyring.invokeMethod<void>('write', {'key': key, 'value': value}),
    (file, all) => _save(file, {...all, key: value}),
  );

  @override
  Future<void> delete(String key) => _or(
    () => _keyring.invokeMethod<void>('delete', {'key': key}),
    (file, all) => _save(file, all..remove(key)),
  );
}
