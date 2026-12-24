import '../api/json.dart';
import 'passkeys.dart';

/// Not available in the Android and Windows apps yet.
Passkeys passkeys() => const _NoPasskeys();

class _NoPasskeys implements Passkeys {
  const _NoPasskeys();
  @override
  bool get supported => false;
  @override
  Future<Json> create(Json options) => throw const PasskeyCancelled();
  @override
  Future<Json> get(Json options) => throw const PasskeyCancelled();
}
