import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../../core/prefs/ui_prefs.dart';
import 'theme_settings.dart';

/// Overridden in `main()` with the instance loaded before the first frame.
final sharedPreferencesProvider = Provider<SharedPreferences>(
  (ref) => throw UnimplementedError(),
);

final appearanceSyncProvider = NotifierProvider<AppearanceSyncController, bool>(
  AppearanceSyncController.new,
);

/// Whether this device uses the account's shared appearance (default) or
/// keeps its own. A device setting: it is never synced.
class AppearanceSyncController extends Notifier<bool> {
  static const _key = 'appearance_sync';

  @override
  bool build() => ref.watch(sharedPreferencesProvider).getBool(_key) ?? true;

  /// Use [ThemeController.setSync], which also moves the look across.
  Future<void> set(bool on) async {
    state = on;
    await ref.read(sharedPreferencesProvider).setBool(_key, on);
  }
}

final themeSettingsProvider = NotifierProvider<ThemeController, ThemeSettings>(
  ThemeController.new,
);

/// The appearance in use: the account's shared one (`appearance` in the
/// synced preferences) while [appearanceSyncProvider] is on, else this
/// device's own. The device copy also covers the time before sign-in.
class ThemeController extends Notifier<ThemeSettings> {
  static const key = 'theme_settings';
  static const path = ['appearance'];

  static Map<String, dynamic> shareable(ThemeSettings t) =>
      t.toJson()..remove('updated_at');

  @override
  ThemeSettings build() {
    if (ref.watch(appearanceSyncProvider)) {
      // Remember the shared look on the device too, for the sign-in screen.
      ref.listen(uiPrefsProvider.select((p) => p.at(path)), (_, v) {
        if (v is Map<String, dynamic>) {
          ref.read(sharedPreferencesProvider).setString(key, jsonEncode(v));
        }
      });
      final shared = ref.watch(uiPrefsProvider.select((p) => p.at(path)));
      if (shared is Map<String, dynamic>) return ThemeSettings.fromJson(shared);
    }
    final raw = ref.watch(sharedPreferencesProvider).getString(key);
    if (raw == null) return const ThemeSettings();
    try {
      final j = jsonDecode(raw);
      if (j is Map<String, dynamic>) return ThemeSettings.fromJson(j);
    } catch (_) {}
    return const ThemeSettings();
  }

  Future<void> update(ThemeSettings Function(ThemeSettings) change) async {
    state = change(state);
    // The device copy is kept either way: it is the look before sign-in.
    await ref
        .read(sharedPreferencesProvider)
        .setString(key, jsonEncode(state.toJson()));
    if (ref.read(appearanceSyncProvider)) {
      await ref.read(uiPrefsProvider.notifier).set(path, shareable(state));
    }
  }

  /// Turns [appearanceSyncProvider] on or off for this device. On: join the
  /// account's look, or share this one if the account has none yet. Off:
  /// keep looking the same until changed here.
  Future<void> setSync(bool on) async {
    final sp = ref.read(sharedPreferencesProvider);
    if (on) {
      final shared = ref.read(uiPrefsProvider).at(path);
      if (shared is! Map<String, dynamic>) {
        await ref.read(uiPrefsProvider.notifier).set(path, shareable(state));
      }
    } else {
      await sp.setString(key, jsonEncode(state.toJson()));
    }
    await ref.read(appearanceSyncProvider.notifier).set(on);
  }
}
