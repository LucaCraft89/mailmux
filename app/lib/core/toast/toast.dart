import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../l10n/l10n.dart';

/// What a toast is about; picks its colours and default icon and how long
/// it stays.
enum ToastTone {
  /// Routine confirmations ("Archived"): the theme's inverse surface.
  neutral,

  /// Work under way ("Sending…"): amber, harmonised with the theme.
  progress,

  /// Done ("Sent"): green, harmonised with the theme.
  success,

  /// Failed ("Couldn't send"): the theme's error container.
  error,
}

@immutable
class ToastAction {
  const ToastAction(this.label, this.onPressed, {this.key});
  final String label;
  final VoidCallback onPressed;
  final Key? key;
}

/// One status message at the top of the window.
@immutable
class Toast {
  const Toast({
    required this.id,
    required this.message,
    this.tone = ToastTone.neutral,
    this.icon,
    this.action,
    this.duration,
    this.key,
    this.deadline,
  });

  final int id;
  final String message;
  final ToastTone tone;
  final IconData? icon;
  final ToastAction? action;

  /// How long it stays; null keeps it until dismissed or updated.
  final Duration? duration;

  /// Finds the toast's card in tests and from the outside.
  final Key? key;

  /// A ring around the icon runs out at this time (an undo window).
  final DateTime? deadline;

  Toast copyWith({
    String? message,
    ToastTone? tone,
    IconData? icon,
    ToastAction? action,
    bool clearAction = false,
    Duration? duration,
    bool sticky = false,
    DateTime? deadline,
    bool clearDeadline = false,
  }) => Toast(
    id: id,
    message: message ?? this.message,
    tone: tone ?? this.tone,
    icon: icon ?? this.icon,
    action: clearAction ? null : action ?? this.action,
    duration: sticky ? null : duration ?? this.duration,
    key: key,
    deadline: clearDeadline ? null : deadline ?? this.deadline,
  );
}

/// How long a toast of [tone] stays when the caller doesn't say.
Duration defaultDuration(ToastTone tone, {bool hasAction = false}) =>
    switch (tone) {
      ToastTone.error => const Duration(seconds: 8),
      _ when hasAction => const Duration(seconds: 6),
      _ => const Duration(seconds: 4),
    };

/// At most this many toasts show at once; the oldest goes first.
const maxToasts = 3;

final toastsProvider = NotifierProvider<ToastController, List<Toast>>(
  ToastController.new,
);

/// The toasts on screen, newest first. Each times out on its own; timers
/// stop while the pointer is over them (see [pause]).
class ToastController extends Notifier<List<Toast>> {
  var _next = 0;
  final _timers = <int, Timer>{};
  final _left = <int, Duration>{};
  final _started = <int, DateTime>{};
  var _paused = false;

  /// The app's current strings, kept by the toast host for toasts raised
  /// away from any widget (a live event).
  AppLocalizations? l10n;

  @override
  List<Toast> build() {
    ref.onDispose(() {
      for (final t in _timers.values) {
        t.cancel();
      }
    });
    return const [];
  }

  /// Shows a toast and returns its id for [update] and [dismiss].
  int show(
    String message, {
    ToastTone tone = ToastTone.neutral,
    IconData? icon,
    ToastAction? action,
    Duration? duration,
    bool sticky = false,
    Key? key,
    DateTime? deadline,
  }) {
    final id = _next++;
    final t = Toast(
      id: id,
      message: message,
      tone: tone,
      icon: icon,
      action: action,
      key: key,
      deadline: deadline,
      duration: sticky
          ? null
          : duration ?? defaultDuration(tone, hasAction: action != null),
    );
    // A toast with the same key replaces the old one (one "Archived" at a time).
    final rest = <Toast>[];
    for (final o in state) {
      if (key != null && o.key == key) {
        _drop(o.id);
      } else {
        rest.add(o);
      }
    }
    while (rest.length >= maxToasts) {
      // Keep work in progress; the oldest routine toast goes first.
      final victim = rest.lastWhere(
        (o) => o.tone != ToastTone.progress,
        orElse: () => rest.last,
      );
      rest.remove(victim);
      _drop(victim.id);
    }
    state = [t, ...rest];
    _arm(t);
    return id;
  }

  int error(String message, {ToastAction? action, Key? key}) => show(
    message,
    tone: ToastTone.error,
    icon: Icons.error_outline,
    action: action,
    key: key,
  );

  int success(String message, {ToastAction? action, Key? key}) => show(
    message,
    tone: ToastTone.success,
    icon: Icons.check_circle_outline,
    action: action,
    key: key,
  );

  bool contains(int id) => state.any((t) => t.id == id);

  /// Changes a toast in place (it morphs rather than leaving); its timer
  /// starts again from its new duration.
  void update(int id, Toast Function(Toast t) change) {
    final i = state.indexWhere((t) => t.id == id);
    if (i < 0) return;
    final t = change(state[i]);
    state = [...state]..[i] = t;
    _drop(id);
    _arm(t);
  }

  void dismiss(int id) {
    _drop(id);
    state = [
      for (final t in state)
        if (t.id != id) t,
    ];
  }

  /// Stops every timer (pointer over the toasts); [resume] goes on.
  void pause() {
    if (_paused) return;
    _paused = true;
    final now = DateTime.now();
    for (final id in _timers.keys.toList()) {
      _timers.remove(id)!.cancel();
      _left[id] = _left[id]! - now.difference(_started[id]!);
    }
  }

  void resume() {
    if (!_paused) return;
    _paused = false;
    for (final t in state) {
      final left = _left[t.id];
      if (left != null) _start(t.id, left);
    }
  }

  void _arm(Toast t) {
    final d = t.duration;
    if (d == null) return;
    _left[t.id] = d;
    if (!_paused) _start(t.id, d);
  }

  void _start(int id, Duration left) {
    _started[id] = DateTime.now();
    _timers[id] = Timer(left.isNegative ? Duration.zero : left, () {
      _timers.remove(id);
      dismiss(id);
    });
  }

  void _drop(int id) {
    _timers.remove(id)?.cancel();
    _left.remove(id);
    _started.remove(id);
  }
}

/// `context.toasts.show(...)` from widgets that have no `ref`.
extension ToastsOf on BuildContext {
  ToastController get toasts => ProviderScope.containerOf(
    this,
    listen: false,
  ).read(toastsProvider.notifier);
}
