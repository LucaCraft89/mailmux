import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../features/theme/theme_controller.dart';
import '../api/api_client.dart';
import '../push/mail_notices.dart';
import '../push/push_messages.dart';
import 'desktop_app_none.dart'
    if (dart.library.io) 'desktop_app_io.dart'
    as impl;

/// What only a program on a computer can do: the window, the start with the
/// computer, and notices of its own.
abstract class DesktopApp {
  /// Whether closing the window leaves the app running.
  bool get keepsRunning;
  Future<void> setKeepsRunning(bool on);

  Future<bool> startsWithComputer();
  Future<void> setStartsWithComputer(bool on);

  /// Brings the window to the front, also a closed one.
  Future<void> show();
  Future<void> quit();

  Future<void> notify(PushNotice notice);

  /// Shows new mail for what it is; the buttons ask [api].
  NoticeTray mail(MailmuxApi api);
}

/// Null in the browser and on phones.
final desktopAppProvider = Provider<DesktopApp?>(
  (ref) => impl.createDesktopApp(ref.watch(sharedPreferencesProvider)),
);
