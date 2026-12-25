import 'dart:io';

import 'device_push.dart';
import 'push_android.dart';
import 'push_desktop.dart';

DevicePush createDevicePush() => Platform.isAndroid
    ? AndroidDevicePush()
    : Platform.isLinux || Platform.isWindows
    ? DesktopDevicePush()
    : const UnsupportedDevicePush();

/// Called from `main` before `runApp`. Returns true when this process was
/// started by the UnifiedPush service in the background (no UI wanted).
Future<bool> initPushBeforeRunApp(List<String> args) async {
  if (!Platform.isAndroid) return false;
  return initAndroidPush(args);
}
