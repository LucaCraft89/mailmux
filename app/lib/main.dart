import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'app.dart';
import 'core/assistants/assistant_link.dart';
import 'core/browser_login/browser_login.dart';
import 'core/desktop/desktop_app_none.dart'
    if (dart.library.io) 'core/desktop/desktop_app_io.dart';
import 'core/home_widget/home_widget.dart';
import 'core/load_failures.dart';
import 'core/push/device_push.dart';
import 'core/sso/sso.dart';
import 'features/theme/app_fonts.dart';
import 'features/theme/theme_controller.dart';

Future<void> main(List<String> args) async {
  captureSsoReturn();
  captureAssistantRequest();
  captureAppRequest();
  WidgetsFlutterBinding.ensureInitialized();
  // Android: the UnifiedPush service may start us headless just to show a
  // notification; then there is no UI to build.
  if (await initPushBeforeRunApp(args)) return;
  // The default from Android 15 on.
  unawaited(SystemChrome.setEnabledSystemUIMode(SystemUiMode.edgeToEdge));
  registerFontLicenses();
  final prefs = await SharedPreferences.getInstance();
  await startDesktopApp(prefs, args);
  startHomeWidget();
  runApp(
    ProviderScope(
      retry: noRetry,
      observers: [loadFailures],
      overrides: [sharedPreferencesProvider.overrideWithValue(prefs)],
      child: const MailmuxApp(),
    ),
  );
}
