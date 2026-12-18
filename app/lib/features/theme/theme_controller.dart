import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'theme_settings.dart';

/// Overridden in `main()` with the instance loaded before the first frame.
final sharedPreferencesProvider = Provider<SharedPreferences>(
  (ref) => throw UnimplementedError(),
);

final themeSettingsProvider = NotifierProvider<ThemeController, ThemeSettings>(
  ThemeController.new,
);

class ThemeController extends Notifier<ThemeSettings> {
  static const _key = 'theme_settings';

  @override
  ThemeSettings build() {
    final raw = ref.watch(sharedPreferencesProvider).getString(_key);
    if (raw == null) return const ThemeSettings();
    try {
      final j = jsonDecode(raw);
      if (j is Map<String, dynamic>) return ThemeSettings.fromJson(j);
    } catch (_) {}
    return const ThemeSettings();
  }

  Future<void> update(ThemeSettings Function(ThemeSettings) change) async {
    state = change(state);
    await ref
        .read(sharedPreferencesProvider)
        .setString(_key, jsonEncode(state.toJson()));
  }
}
