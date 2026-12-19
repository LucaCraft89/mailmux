import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../features/theme/theme_controller.dart';

/// Whether this device vibrates for swipes and taps. A per-device setting,
/// on by default; it is never synced.
final hapticsEnabledProvider = NotifierProvider<HapticsController, bool>(
  HapticsController.new,
);

class HapticsController extends Notifier<bool> {
  static const _key = 'haptics';

  @override
  bool build() => ref.watch(sharedPreferencesProvider).getBool(_key) ?? true;

  void set(bool on) {
    if (on == state) return;
    state = on;
    unawaited(ref.read(sharedPreferencesProvider).setBool(_key, on));
  }
}

/// Whether this platform has a haptic motor worth driving: phones only.
bool get hapticsSupported =>
    !kIsWeb &&
    (defaultTargetPlatform == TargetPlatform.android ||
        defaultTargetPlatform == TargetPlatform.iOS);

/// Subtle haptic feedback. Every call is a no-op on web and desktop, and
/// when the device setting is off. [ref] is a `WidgetRef` or a `Ref`.
abstract final class Haptics {
  /// A tick: a threshold crossed, a toggle, a step.
  static void tick(Object ref) => _fire(ref, HapticFeedback.selectionClick);

  /// A light tap: an action ran, a drag began.
  static void light(Object ref) => _fire(ref, HapticFeedback.lightImpact);

  /// A firmer bump: something went wrong.
  static void medium(Object ref) => _fire(ref, HapticFeedback.mediumImpact);

  static void _fire(Object ref, Future<void> Function() feedback) {
    if (!hapticsSupported) return;
    final on = switch (ref) {
      WidgetRef r => r.read(hapticsEnabledProvider),
      Ref r => r.read(hapticsEnabledProvider),
      _ => throw ArgumentError('Expected a WidgetRef or a Ref'),
    };
    if (on) unawaited(feedback());
  }
}
