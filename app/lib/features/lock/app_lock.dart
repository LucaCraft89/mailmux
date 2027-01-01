import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/brand.dart';
import '../../l10n/l10n.dart';
import '../theme/theme_controller.dart';

const _channel = MethodChannel('mailmux/app_lock');

/// Whether the phone has a screen lock to ask for; null where Mailmux cannot
/// be locked.
final screenLockProvider = FutureProvider.autoDispose<bool?>((ref) async {
  if (kIsWeb || defaultTargetPlatform != TargetPlatform.android) return null;
  try {
    return await _channel.invokeMethod<bool>('secure');
  } on MissingPluginException {
    return null;
  }
});

@immutable
class AppLockState {
  const AppLockState({this.after, this.locked = false});

  /// Minutes away from Mailmux after which it locks; null: never.
  final int? after;
  final bool locked;
}

final appLockProvider = NotifierProvider<AppLock, AppLockState>(AppLock.new);

/// Asks for the phone's fingerprint or PIN before Mailmux shows anything. Set
/// on each device.
class AppLock extends Notifier<AppLockState> {
  static const _key = 'app_lock_minutes';
  static const choices = [0, 1, 5, 15, 60];

  DateTime? _left;
  bool _asking = false;
  DateTime _asked = DateTime(0);

  @override
  AppLockState build() {
    final after = ref.watch(sharedPreferencesProvider).getInt(_key);
    final life = AppLifecycleListener(onHide: _leave, onShow: _back);
    ref.onDispose(life.dispose);
    if (after != null) _hide(true);
    return AppLockState(after: after, locked: after != null);
  }

  void _leave() {
    // The phone's own question for the PIN can cover the app.
    if (_asking || state.after == null || state.locked) return;
    _left = DateTime.now();
    if (state.after == 0) _lock();
  }

  void _back() {
    final left = _left;
    _left = null;
    if (left == null || state.locked) return;
    final away = DateTime.now().difference(left);
    // A clock set back does not open it.
    if (away.isNegative || away.inMinutes >= (state.after ?? 0)) _lock();
  }

  void _lock() => state = AppLockState(after: state.after, locked: true);

  /// Just asked, and told no: the question would come back for ever.
  bool get justAsked =>
      _asking || DateTime.now().difference(_asked).inSeconds < 2;

  Future<bool> _ask(String title) async {
    if (_asking) return false;
    _asking = true;
    try {
      // Without a screen lock the phone is open to anyone already.
      if (await _channel.invokeMethod<bool>('secure') == false) return true;
      return await _channel.invokeMethod<bool>('ask', title) ?? false;
    } on PlatformException {
      return false;
    } finally {
      _asking = false;
      _asked = DateTime.now();
    }
  }

  Future<void> unlock(String title) async {
    if (await _ask(title)) state = AppLockState(after: state.after);
  }

  /// Turns it on, once the phone has shown that it can ask, or off.
  Future<void> turn(bool on, String title) async {
    if (!await _ask(title)) return;
    await set(on ? 1 : null);
  }

  Future<void> set(int? after) async {
    final prefs = ref.read(sharedPreferencesProvider);
    state = AppLockState(after: after);
    _hide(after != null);
    await (after == null ? prefs.remove(_key) : prefs.setInt(_key, after));
  }

  void _hide(bool on) =>
      unawaited(_channel.invokeMethod<void>('hide', on).onError((_, _) {}));
}

/// Around the whole app, so that it hears of the back button first: what is
/// behind the lock must not go back.
class AppLockBack extends ConsumerStatefulWidget {
  const AppLockBack({super.key, required this.child});
  final Widget child;

  @override
  ConsumerState<AppLockBack> createState() => _AppLockBackState();
}

class _AppLockBackState extends ConsumerState<AppLockBack>
    with WidgetsBindingObserver {
  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  Future<bool> didPopRoute() async {
    if (!ref.read(appLockProvider).locked) return false;
    await SystemNavigator.pop();
    return true;
  }

  @override
  Widget build(BuildContext context) => widget.child;
}

/// Covers [child] while Mailmux is locked. What is open there stays as it is.
class AppLockGate extends ConsumerWidget {
  const AppLockGate({super.key, required this.child});
  final Widget child;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final locked = ref.watch(appLockProvider.select((s) => s.locked));
    return Stack(
      fit: StackFit.expand,
      children: [
        ExcludeFocus(
          excluding: locked,
          child: Visibility(
            visible: !locked,
            maintainState: true,
            child: child,
          ),
        ),
        if (locked) const _LockScreen(),
      ],
    );
  }
}

class _LockScreen extends ConsumerStatefulWidget {
  const _LockScreen();

  @override
  ConsumerState<_LockScreen> createState() => _LockScreenState();
}

class _LockScreenState extends ConsumerState<_LockScreen> {
  late final AppLifecycleListener _life;

  @override
  void initState() {
    super.initState();
    _life = AppLifecycleListener(onResume: _askAgain);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      // Locked on the way out: asked on the way back in.
      final now = WidgetsBinding.instance.lifecycleState;
      if (now == null || now == AppLifecycleState.resumed) _askAgain();
    });
  }

  @override
  void dispose() {
    _life.dispose();
    super.dispose();
  }

  void _askAgain() {
    if (mounted && !ref.read(appLockProvider.notifier).justAsked) _unlock();
  }

  void _unlock() =>
      ref.read(appLockProvider.notifier).unlock(context.l10n.appLockAsk);

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    return Material(
      key: const Key('appLock'),
      color: cs.surface,
      child: SafeArea(
        child: Center(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            spacing: 24,
            children: [
              MailmuxMark(size: 88, color: cs.primary),
              Text(l.appLocked, style: Theme.of(context).textTheme.titleLarge),
              FilledButton.icon(
                key: const Key('appLock.unlock'),
                onPressed: _unlock,
                icon: const Icon(Icons.lock_open_outlined),
                label: Text(l.appUnlock),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Its switch in the settings, and how soon it locks.
class AppLockSetting extends ConsumerWidget {
  const AppLockSetting({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final after = ref.watch(appLockProvider.select((s) => s.after));
    final can = ref.watch(screenLockProvider).value ?? false;
    final lock = ref.read(appLockProvider.notifier);
    String name(int m) => m == 0 ? l.appLockAtOnce : l.appLockMinutes(m);
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        SwitchListTile(
          key: const Key('appLock.switch'),
          title: Text(l.appLock),
          subtitle: Text(
            can || after != null ? l.appLockHint : l.appLockNoScreenLock,
          ),
          value: after != null,
          onChanged: can || after != null
              ? (on) => lock.turn(on, l.appLockAsk)
              : null,
        ),
        if (after != null)
          ListTile(
            title: Text(l.appLockWhen),
            trailing: DropdownButtonHideUnderline(
              child: DropdownButton<int>(
                key: const Key('appLock.after'),
                value: AppLock.choices.contains(after) ? after : 1,
                items: [
                  for (final m in AppLock.choices)
                    DropdownMenuItem(value: m, child: Text(name(m))),
                ],
                onChanged: (m) => m == null ? null : lock.set(m),
              ),
            ),
          ),
      ],
    );
  }
}
