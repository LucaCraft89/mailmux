import 'package:shared_preferences/shared_preferences.dart';

import 'desktop_app.dart';

DesktopApp? createDesktopApp(SharedPreferences prefs) => null;

Future<void> startDesktopApp(SharedPreferences prefs, List<String> args) =>
    Future.value();
