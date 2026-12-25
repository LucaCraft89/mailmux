import 'dart:io';

String? defaultServerUrl() => null;

String deviceName() {
  final os = Platform.isAndroid
      ? 'Android'
      : Platform.isWindows
      ? 'Windows'
      : Platform.isLinux
      ? 'Linux'
      : Platform.operatingSystem;
  final host = Platform.localHostname;
  return 'Mailmux on $os ($host)';
}
