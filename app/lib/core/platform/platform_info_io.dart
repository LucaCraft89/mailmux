import 'dart:ffi' show Abi;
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

({String kind, String detail}) systemInfo() => (
  kind: Platform.isAndroid
      ? 'Android'
      : Platform.isWindows
      ? 'Windows'
      : 'Linux',
  detail: Platform.operatingSystemVersion,
);

String? appFile() => switch (Abi.current()) {
  Abi.androidArm64 => '-android-arm64-v8a.apk',
  Abi.androidArm => '-android-armeabi-v7a.apk',
  Abi.androidX64 => '-android-x86_64.apk',
  Abi.windowsX64 => '-windows-x64.zip',
  Abi.linuxX64 => _linux('x86_64', 'amd64'),
  Abi.linuxArm64 => _linux('aarch64', 'arm64'),
  _ => null,
};

String? _linux(String machine, String debian) {
  if (Platform.environment.containsKey('APPIMAGE')) {
    return '-linux-$machine.AppImage';
  }
  // Elsewhere somebody built it, and updates it the same way.
  return Platform.resolvedExecutable.startsWith('/opt/mailmux/')
      ? '-linux-$debian.deb'
      : null;
}
