import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/desktop/desktop_app.dart';
import '../../core/providers.dart';
import '../../core/push/device_push.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../theme/theme_controller.dart';
import '../../core/toast/toast.dart';
import 'quiet_hours.dart';
import '../../core/widgets/loading.dart';

/// Whether this device is subscribed (browser or UnifiedPush state).
final pushEnabledProvider = FutureProvider.autoDispose<bool>(
  (ref) => ref.watch(devicePushProvider).isEnabled(),
);

/// The Android app: its notifications can show the mail itself.
bool get isAndroidApp =>
    !kIsWeb && defaultTargetPlatform == TargetPlatform.android;

const _kPushUser = 'push_user';

/// Notifications end on the server when the device is signed out there. Once
/// the same user is back this registers the device again; for anybody else
/// they stay off until they turn them on.
final pushFollowsUserProvider = FutureProvider.autoDispose<void>((ref) async {
  final me = ref.watch(sessionProvider.select((s) => s.user?.id));
  final push = ref.watch(devicePushProvider);
  final api = ref.watch(apiProvider);
  final prefs = ref.watch(sharedPreferencesProvider);
  if (me == null || !push.isSupported) return;
  try {
    if (!await push.isEnabled()) return;
    if ((prefs.getString(_kPushUser) ?? me) == me) {
      await push.enable(api);
      await prefs.setString(_kPushUser, me);
    } else {
      await push.disable(api);
    }
  } catch (_) {
    // Offline, or the permission is gone: the next start tries again.
  }
});

final _wayProvider = FutureProvider.autoDispose<(PushWay, bool)?>((ref) async {
  final push = ref.watch(devicePushProvider);
  if (push case final PushWays ways) {
    return (await ways.way(), await ways.otherApps());
  }
  return null;
});

/// All of this user's devices that receive notifications.
final pushDevicesProvider = FutureProvider.autoDispose<List<PushDevice>>(
  (ref) => ref.watch(apiProvider).pushSubscriptions(),
);

String describePushFailure(AppLocalizations l, PushSetupException e) =>
    switch (e.reason) {
      PushFailure.unsupported =>
        e.detail == 'server' ? l.pushServerUnsupported : l.pushUnavailable,
      PushFailure.permissionDenied => l.pushPermissionDenied,
      PushFailure.oldServer => l.pushOldServer,
      PushFailure.timeout => l.pushTimeout,
      PushFailure.cancelled || PushFailure.failed => l.pushSetupFailed,
    };

/// Settings: "Notifications on this device", a test button and the list of
/// registered devices.
class NotificationsPanel extends ConsumerStatefulWidget {
  const NotificationsPanel({super.key});

  @override
  ConsumerState<NotificationsPanel> createState() => _NotificationsPanelState();
}

class _NotificationsPanelState extends ConsumerState<NotificationsPanel> {
  bool _busy = false;
  bool _testing = false;

  void _snack(String text) {
    if (!mounted) return;
    context.toasts.show(text);
  }

  Future<PushApp?> _choose(List<PushApp> apps) async {
    if (!mounted) return null;
    return showDialog<PushApp>(
      context: context,
      builder: (context) => SimpleDialog(
        title: Text(context.l10n.pushChooseApp),
        children: [
          for (final a in apps)
            SimpleDialogOption(
              key: Key('push.app.${a.id}'),
              padding: EdgeInsets.zero,
              onPressed: () => Navigator.of(context).pop(a),
              child: ListTile(
                title: Text(a.name),
                subtitle: a == PushApp.own
                    ? Text(context.l10n.pushOwnHint)
                    : a.name == a.id
                    ? null
                    : Text(a.id),
              ),
            ),
        ],
      ),
    );
  }

  Future<void> _toggle(bool on) async {
    final l = context.l10n;
    final push = ref.read(devicePushProvider);
    final api = ref.read(apiProvider);
    setState(() => _busy = true);
    try {
      if (on) {
        await push.enable(api, choose: _choose);
        if (push case final PushWays ways) {
          final now = await ways.way();
          if (now.app == null && now.restricted) await ways.askUnrestricted();
        }
        final me = ref.read(sessionProvider).user?.id;
        if (me != null) {
          await ref.read(sharedPreferencesProvider).setString(_kPushUser, me);
        }
      } else {
        await push.disable(api);
      }
    } on PushSetupException catch (e) {
      if (e.reason != PushFailure.cancelled) {
        _snack(describePushFailure(l, e));
      }
    } on ApiException catch (e) {
      _snack(
        e is NotFoundException ? l.pushServerUnsupported : describeError(l, e),
      );
    } catch (_) {
      _snack(l.pushSetupFailed);
    } finally {
      if (mounted) {
        setState(() => _busy = false);
        ref.invalidate(pushEnabledProvider);
        ref.invalidate(pushDevicesProvider);
        ref.invalidate(_wayProvider);
      }
    }
  }

  Future<void> _test() async {
    final l = context.l10n;
    setState(() => _testing = true);
    try {
      final r = await ref.read(apiProvider).testPush();
      // This app is no device that the server knows of.
      final here =
          ref.read(desktopAppProvider) != null &&
          await ref.read(devicePushProvider).isEnabled();
      _snack(l.pushTestResult(r.delivered + (here ? 1 : 0), r.failed));
      ref.invalidate(pushDevicesProvider);
    } on ApiException catch (e) {
      _snack(
        e is NotFoundException ? l.pushServerUnsupported : describeError(l, e),
      );
    } finally {
      if (mounted) setState(() => _testing = false);
    }
  }

  Future<void> _remove(PushDevice d) async {
    final l = context.l10n;
    try {
      await ref.read(apiProvider).deletePushSubscription(d.id);
    } on NotFoundException {
      // Already gone.
    } on ApiException catch (e) {
      _snack(describeError(l, e));
    }
    ref.invalidate(pushDevicesProvider);
    ref.invalidate(pushEnabledProvider);
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final locale = Localizations.localeOf(context).toLanguageTag();
    final push = ref.watch(devicePushProvider);
    final desktop = ref.watch(desktopAppProvider) != null;
    final enabled = ref.watch(pushEnabledProvider);
    final devices = ref.watch(pushDevicesProvider);

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (push.isSupported)
          SwitchListTile(
            key: const Key('push.toggle'),
            contentPadding: EdgeInsets.zero,
            title: Text(l.pushThisDevice),
            subtitle: Text(
              desktop
                  ? l.pushThisComputerHint
                  : isAndroidApp
                  ? l.pushThisPhoneHint
                  : l.pushThisDeviceHint,
            ),
            value: enabled.value ?? false,
            onChanged: _busy || enabled.isLoading ? null : _toggle,
          )
        else
          ListTile(
            key: const Key('push.unavailable'),
            contentPadding: EdgeInsets.zero,
            leading: const Icon(Icons.notifications_off_outlined),
            title: Text(l.pushThisDevice),
            subtitle: Text(l.pushUnavailable),
          ),
        if (push is PushWays && (enabled.value ?? false))
          _Way(onChange: _busy ? null : () => _toggle(true)),
        if ((isAndroidApp || desktop) &&
            push.isSupported &&
            (enabled.value ?? false))
          SwitchListTile(
            key: const Key('push.details'),
            contentPadding: EdgeInsets.zero,
            title: Text(l.pushDetails),
            subtitle: Text(
              desktop ? l.pushDetailsHintComputer : l.pushDetailsHint,
            ),
            value:
                ref.read(sharedPreferencesProvider).getBool(noticeDetailsKey) ??
                true,
            onChanged: (on) async {
              await ref
                  .read(sharedPreferencesProvider)
                  .setBool(noticeDetailsKey, on);
              if (mounted) setState(() {});
            },
          ),
        if (desktop) const DesktopPanel(),
        const SizedBox(height: 8),
        Align(
          alignment: AlignmentDirectional.centerStart,
          child: FilledButton.tonalIcon(
            key: const Key('push.test'),
            onPressed: _testing ? null : _test,
            icon: const Icon(Icons.notifications_active_outlined),
            label: Text(l.pushSendTest),
          ),
        ),
        const SizedBox(height: 8),
        const QuietHoursPanel(),
        const SizedBox(height: 16),
        Text(l.pushDevices, style: t.textTheme.labelLarge),
        devices.when(
          loading: () =>
              const Padding(padding: EdgeInsets.all(12), child: Loading()),
          error: (e, _) => Padding(
            padding: const EdgeInsets.only(top: 8),
            child: Text(
              e is NotFoundException
                  ? l.pushServerUnsupported
                  : describeError(l, e),
            ),
          ),
          data: (list) => list.isEmpty
              ? Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: Text(l.pushNoDevices, style: t.textTheme.bodySmall),
                )
              : Column(
                  children: [
                    for (final d in list)
                      ListTile(
                        key: Key('push.device.${d.id}'),
                        contentPadding: EdgeInsets.zero,
                        leading: Icon(
                          d.kind == PushKind.unifiedpush ||
                                  d.kind == PushKind.app
                              ? Icons.phone_android
                              : Icons.web,
                        ),
                        title: Text(d.deviceName.isEmpty ? '—' : d.deviceName),
                        subtitle: Text(
                          d.lastSuccessAt == null
                              ? l.pushNeverDelivered
                              : l.pushLastDelivered(
                                  formatFullDate(
                                    d.lastSuccessAt,
                                    locale: locale,
                                  ),
                                ),
                        ),
                        trailing: TextButton(
                          key: Key('push.remove.${d.id}'),
                          onPressed: () => _remove(d),
                          child: Text(l.remove),
                        ),
                      ),
                  ],
                ),
        ),
      ],
    );
  }
}

final _startsWithComputerProvider = FutureProvider.autoDispose<bool>(
  (ref) async =>
      await ref.watch(desktopAppProvider)?.startsWithComputer() ?? false,
);

/// Linux and Windows: whether the app runs without its window.
class DesktopPanel extends ConsumerStatefulWidget {
  const DesktopPanel({super.key});

  @override
  ConsumerState<DesktopPanel> createState() => _DesktopPanelState();
}

class _DesktopPanelState extends ConsumerState<DesktopPanel> {
  Future<void> _try(Future<void> Function() change) async {
    try {
      await change();
    } catch (_) {
      if (mounted) context.toasts.error(context.l10n.desktopChangeFailed);
    }
    if (!mounted) return;
    ref.invalidate(_startsWithComputerProvider);
    setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final app = ref.watch(desktopAppProvider)!;
    final starts = ref.watch(_startsWithComputerProvider);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        SwitchListTile(
          key: const Key('desktop.keepRunning'),
          contentPadding: EdgeInsets.zero,
          title: Text(l.desktopKeepRunning),
          subtitle: Text(l.desktopKeepRunningHint),
          value: app.keepsRunning,
          onChanged: (on) => _try(() => app.setKeepsRunning(on)),
        ),
        SwitchListTile(
          key: const Key('desktop.autostart'),
          contentPadding: EdgeInsets.zero,
          title: Text(l.desktopAutostart),
          subtitle: Text(l.desktopAutostartHint),
          value: starts.value ?? false,
          onChanged: starts.isLoading
              ? null
              : (on) => _try(() => app.setStartsWithComputer(on)),
        ),
        if (app.keepsRunning)
          Align(
            alignment: AlignmentDirectional.centerStart,
            child: TextButton.icon(
              key: const Key('desktop.quit'),
              onPressed: () => _try(app.quit),
              icon: const Icon(Icons.power_settings_new),
              label: Text(l.desktopQuit),
            ),
          ),
      ],
    );
  }
}

/// Which app delivers notifications to this phone, and what may hold them up.
class _Way extends ConsumerStatefulWidget {
  const _Way({required this.onChange});
  final VoidCallback? onChange;

  @override
  ConsumerState<_Way> createState() => _WayState();
}

class _WayState extends ConsumerState<_Way> {
  // Back from the settings of the phone.
  late final _resumed = AppLifecycleListener(
    onResume: () => ref.invalidate(_wayProvider),
  );

  @override
  void initState() {
    super.initState();
    _resumed;
  }

  @override
  void dispose() {
    _resumed.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final value = ref.watch(_wayProvider).value;
    if (value == null) return const SizedBox.shrink();
    final (way, others) = value;
    final ways = ref.read(devicePushProvider) as PushWays;
    return Column(
      children: [
        ListTile(
          key: const Key('push.way'),
          contentPadding: EdgeInsets.zero,
          title: Text(l.pushVia(way.app?.name ?? PushApp.own.name)),
          subtitle: Text(way.app == null ? l.pushOwnHint : l.pushAppHint),
          trailing: others || way.app != null
              ? TextButton(
                  key: const Key('push.way.change'),
                  onPressed: widget.onChange,
                  child: Text(l.change),
                )
              : null,
        ),
        if (way.restricted)
          ListTile(
            key: const Key('push.unrestricted'),
            contentPadding: EdgeInsets.zero,
            leading: Icon(Icons.battery_alert_outlined, color: cs.error),
            title: Text(l.pushRestricted),
            subtitle: Text(l.pushRestrictedHint),
            trailing: FilledButton.tonal(
              onPressed: ways.askUnrestricted,
              child: Text(l.pushAllow),
            ),
          ),
        if (way.autostart)
          ListTile(
            key: const Key('push.autostart'),
            contentPadding: EdgeInsets.zero,
            title: Text(l.pushAutostart),
            subtitle: Text(l.pushAutostartHint),
            trailing: const Icon(Icons.open_in_new),
            onTap: ways.openAutostart,
          ),
      ],
    );
  }
}
