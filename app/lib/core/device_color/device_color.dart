import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

const _channel = MethodChannel('mailmux/device_color');

/// The colour of the device, as ARGB: from the wallpaper on Android 12 and
/// later, the accent colour on Linux and Windows. Null where there is none.
class DeviceColor extends AsyncNotifier<int?> {
  @override
  Future<int?> build() {
    if (kIsWeb) return Future.value();
    // It may have changed while the user was elsewhere.
    final back = AppLifecycleListener(
      onResume: () async {
        final now = await _read();
        if (ref.mounted) state = AsyncData(now);
      },
    );
    ref.onDispose(back.dispose);
    return _read();
  }

  static Future<int?> _read() async {
    try {
      final c = await _channel.invokeMethod<int>('get');
      return c == null ? null : 0xFF000000 | c;
    } on MissingPluginException {
      return null;
    } on PlatformException {
      return null;
    }
  }
}

final deviceColorProvider = AsyncNotifierProvider<DeviceColor, int?>(
  DeviceColor.new,
);
