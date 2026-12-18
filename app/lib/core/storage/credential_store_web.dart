import 'package:web/web.dart' as web;

import 'credential_store.dart';

CredentialStore createCredentialStore() => _LocalStorageCredentialStore();

/// See the trade-off note on [CredentialStore].
class _LocalStorageCredentialStore implements CredentialStore {
  static const _prefix = 'mailmux.';

  @override
  Future<String?> read(String key) async =>
      web.window.localStorage.getItem('$_prefix$key');

  @override
  Future<void> write(String key, String value) async =>
      web.window.localStorage.setItem('$_prefix$key', value);

  @override
  Future<void> delete(String key) async =>
      web.window.localStorage.removeItem('$_prefix$key');
}
