import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../features/auth/session_controller.dart';
import '../api/api_error.dart';
import '../api/json.dart';
import 'passkeys_io.dart'
    if (dart.library.js_interop) 'passkeys_web.dart'
    as impl;

/// The user or the device called the passkey prompt off, or it failed
/// there: browsers do not tell these apart, on purpose.
class PasskeyCancelled implements Exception {
  const PasskeyCancelled();
}

/// The device's passkeys (WebAuthn). Options and results are in the JSON
/// form of the standard, with binary fields in base64url.
abstract class Passkeys {
  bool get supported;
  Future<Json> create(Json options);
  Future<Json> get(Json options);
}

final passkeysProvider = Provider<Passkeys>((_) => impl.passkeys());

/// Whether passkeys work here: on this device and with this server.
final passkeysUsableProvider = FutureProvider.autoDispose<bool>((ref) async {
  if (!ref.watch(passkeysProvider).supported) return false;
  try {
    return await ref.watch(apiProvider).passkeysAvailable();
  } on ApiException {
    return false;
  }
});
