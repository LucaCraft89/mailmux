import 'package:shared_preferences/shared_preferences.dart';

import '../api/api_client.dart';
import 'device_push.dart';

const _kEnabled = 'push.desktop.enabled';

/// Linux and Windows: the server tells the running app over its live
/// connection, so there is nothing to register. On until turned off.
class DesktopDevicePush implements DevicePush {
  @override
  bool get isSupported => true;

  @override
  Future<bool> isEnabled() async =>
      (await SharedPreferences.getInstance()).getBool(_kEnabled) ?? true;

  @override
  Future<void> enable(MailmuxApi api, {ChoosePushApp? choose}) => _set(true);

  @override
  Future<void> disable(MailmuxApi api) => _set(false);

  Future<void> _set(bool on) async =>
      (await SharedPreferences.getInstance()).setBool(_kEnabled, on);
}
