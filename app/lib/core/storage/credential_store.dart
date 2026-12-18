import 'credential_store_io.dart'
    if (dart.library.js_interop) 'credential_store_web.dart'
    as impl;

/// Where the server URL and session token live.
///
/// * Android / Windows: `flutter_secure_storage` (Android Keystore, Windows
///   Credential Manager / DPAPI).
/// * Web: `window.localStorage`. A browser has no secret store that script
///   cannot read, so the token is as safe as the origin is free of XSS. The
///   server serves the app itself with a strict CSP and sanitises mail HTML,
///   which is rendered only inside a sandboxed iframe; sessions can be revoked
///   from Settings at any time. Encrypting with a key that also lives in the
///   browser would add no real protection, so we do not pretend to.
abstract class CredentialStore {
  Future<String?> read(String key);
  Future<void> write(String key, String value);
  Future<void> delete(String key);

  factory CredentialStore.platform() => impl.createCredentialStore();
}

/// In-memory store for tests.
class MemoryCredentialStore implements CredentialStore {
  MemoryCredentialStore([Map<String, String>? initial])
    : values = {...?initial};
  final Map<String, String> values;

  @override
  Future<String?> read(String key) async => values[key];

  @override
  Future<void> write(String key, String value) async => values[key] = value;

  @override
  Future<void> delete(String key) async => values.remove(key);
}
