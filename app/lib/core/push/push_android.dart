import 'dart:async';
import 'dart:ui' show Color, Locale, PlatformDispatcher;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_local_notifications/flutter_local_notifications.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:unifiedpush/unifiedpush.dart';

import '../../l10n/gen/app_localizations.dart';
import '../api/api_client.dart';
import '../api/api_error.dart';
import '../api/models.dart';
import '../platform/platform_info.dart';
import '../storage/credential_store.dart';
import 'device_push.dart';
import 'push_messages.dart';

// Android push through UnifiedPush: a distributor app (ntfy, NextPush, a
// FCM-backed embedded distributor, ...) holds the connection and hands us
// Web Push messages, already decrypted with the key set it generated for this
// registration. We show them with flutter_local_notifications.
//
// NOT RUN: there is no Android SDK or device where this was written. It is
// checked by `flutter analyze` only; registration, endpoint changes,
// background delivery (the UnifiedPush service starts `main` in a headless
// engine with `--unifiedpush-bg`) and notification display still need
// testing on a device with a distributor installed.

const _instance = 'mailmux';
const _kEnabled = 'push.android.enabled';
const _kEndpoint = 'push.android.endpoint';
const _kVapid = 'push.android.vapid';

// Same keys as SessionController uses in the credential store.
const _kServer = 'server_url';
const _kToken = 'session_token';

final _notifications = FlutterLocalNotificationsPlugin();
bool _notificationsReady = false;

/// Set while [AndroidDevicePush.enable] waits for the distributor's answer.
Completer<PushEndpoint>? _pendingEndpoint;

Future<bool> initAndroidPush(List<String> args) async {
  final background = args.contains('--unifiedpush-bg');
  try {
    await UnifiedPush.initialize(
      onNewEndpoint: _onNewEndpoint,
      onRegistrationFailed: _onRegistrationFailed,
      onUnregistered: _onUnregistered,
      onMessage: _onMessage,
    );
    final prefs = await SharedPreferences.getInstance();
    // The connector wants register() at every start while enabled.
    if (!background && (prefs.getBool(_kEnabled) ?? false)) {
      unawaited(
        UnifiedPush.register(
          instance: _instance,
          vapid: prefs.getString(_kVapid),
        ),
      );
    }
  } catch (e) {
    debugPrint('UnifiedPush init failed: $e');
  }
  return background;
}

AppLocalizations _strings() {
  final locale = PlatformDispatcher.instance.locale;
  final supported = AppLocalizations.supportedLocales.any(
    (l) => l.languageCode == locale.languageCode,
  );
  return lookupAppLocalizations(
    supported ? Locale(locale.languageCode) : const Locale('en'),
  );
}

PushStrings _pushStrings() {
  final l = _strings();
  return PushStrings(
    title: 'Mailmux',
    newMessages: l.pushNewMessages,
    needsReauth: l.pushNeedsReauth,
    test: l.pushTestBody,
    snoozeEnded: l.pushSnoozeEnded,
    noAnswer: l.pushNoAnswer,
    approvalNeeded: l.pushApprovalNeeded,
    digestReady: l.digestReady,
    notSent: l.pushNotSent,
    diskLow: l.pushDiskLow,
    diskFull: l.pushDiskFull,
    newLogin: l.pushNewLogin,
  );
}

Future<void> _ensureNotifications() async {
  if (_notificationsReady) return;
  await _notifications.initialize(
    settings: const InitializationSettings(
      android: AndroidInitializationSettings('ic_notification'),
    ),
  );
  _notificationsReady = true;
}

/// API client from stored credentials, for callbacks that run without UI.
Future<MailmuxApi?> _storedApi() async {
  final store = CredentialStore.platform();
  final server = await store.read(_kServer);
  final token = await store.read(_kToken);
  if (server == null || token == null) return null;
  try {
    return MailmuxApi(server: normaliseServerUrl(server), token: token);
  } on FormatException {
    return null;
  }
}

Future<void> _postEndpoint(MailmuxApi api, PushEndpoint e) async {
  final keys = e.pubKeySet;
  if (keys == null) {
    throw const PushSetupException(PushFailure.failed, 'no key set');
  }
  final prefs = await SharedPreferences.getInstance();
  final old = prefs.getString(_kEndpoint);
  await api.subscribePush(
    PushSubscriptionRequest(
      kind: PushKind.unifiedpush,
      endpoint: e.url,
      p256dh: keys.pubKey,
      auth: keys.auth,
      deviceName: deviceName(),
    ),
  );
  await prefs.setString(_kEndpoint, e.url);
  if (old != null && old != e.url) {
    try {
      await api.unsubscribePush(old);
    } on ApiException {
      // The server drops dead endpoints on its own.
    }
  }
}

void _onNewEndpoint(PushEndpoint endpoint, String instance) {
  if (instance != _instance) return;
  final pending = _pendingEndpoint;
  if (pending != null && !pending.isCompleted) {
    pending.complete(endpoint);
    return;
  }
  // Endpoint changed (or re-sent at start): register it again.
  unawaited(() async {
    final prefs = await SharedPreferences.getInstance();
    if (!(prefs.getBool(_kEnabled) ?? false)) return;
    final api = await _storedApi();
    if (api == null) return;
    try {
      await _postEndpoint(api, endpoint);
    } catch (e) {
      debugPrint('push endpoint update failed: $e');
    }
  }());
}

void _onRegistrationFailed(FailedReason reason, String instance) {
  if (instance != _instance) return;
  final pending = _pendingEndpoint;
  if (pending != null && !pending.isCompleted) {
    pending.completeError(PushSetupException(PushFailure.failed, reason.name));
  }
}

void _onUnregistered(String instance) {
  if (instance != _instance) return;
  unawaited(() async {
    final prefs = await SharedPreferences.getInstance();
    final old = prefs.getString(_kEndpoint);
    await prefs.setBool(_kEnabled, false);
    await prefs.remove(_kEndpoint);
    if (old == null) return;
    final api = await _storedApi();
    try {
      await api?.unsubscribePush(old);
    } catch (_) {}
  }());
}

void _onMessage(PushMessage message, String instance) {
  if (instance != _instance || !message.decrypted) return;
  final notice = noticeForBytes(message.content, _pushStrings());
  if (notice == null) return;
  unawaited(() async {
    try {
      await _ensureNotifications();
      final l = _strings();
      await _notifications.show(
        // One notification per tag: new-mail pushes replace each other.
        id: notice.tag.hashCode & 0x7fffffff,
        title: notice.title,
        body: notice.body,
        notificationDetails: NotificationDetails(
          android: AndroidNotificationDetails(
            'mailmux',
            l.pushChannelName,
            channelDescription: l.pushChannelDescription,
            tag: notice.tag,
            onlyAlertOnce: !notice.renotify,
            color: const Color(0xFF228B22),
            category: AndroidNotificationCategory.email,
          ),
        ),
      );
    } catch (e) {
      debugPrint('notification failed: $e');
    }
  }());
}

Future<String> _appName(String id) async {
  const apps = MethodChannel('mailmux/apps');
  return await apps.invokeMethod<String>('name', id) ?? id;
}

class AndroidDevicePush implements DevicePush {
  static const endpointTimeout = Duration(seconds: 30);

  @override
  bool get isSupported => true;

  @override
  Future<bool> isEnabled() async {
    final prefs = await SharedPreferences.getInstance();
    if (!(prefs.getBool(_kEnabled) ?? false)) return false;
    return await UnifiedPush.getDistributor() != null;
  }

  @override
  Future<void> enable(MailmuxApi api, {ChoosePushApp? choose}) async {
    await _ensureNotifications();
    final granted = await _notifications
        .resolvePlatformSpecificImplementation<
          AndroidFlutterLocalNotificationsPlugin
        >()
        ?.requestNotificationsPermission();
    if (granted == false) {
      throw const PushSetupException(PushFailure.permissionDenied);
    }
    final String vapid;
    try {
      vapid = await api.pushVapidKey();
    } on NotFoundException {
      throw const PushSetupException(PushFailure.unsupported, 'server');
    }
    if (!await UnifiedPush.tryUseCurrentOrDefaultDistributor()) {
      final all = await UnifiedPush.getDistributors();
      if (all.isEmpty) {
        throw const PushSetupException(PushFailure.noDistributor);
      }
      var id = all.first;
      if (all.length > 1 && choose != null) {
        final picked = await choose([
          for (final id in all) PushApp(id, await _appName(id)),
        ]);
        if (picked == null) {
          throw const PushSetupException(PushFailure.cancelled);
        }
        id = picked.id;
      }
      await UnifiedPush.saveDistributor(id);
    }
    final pending = _pendingEndpoint = Completer<PushEndpoint>();
    final PushEndpoint endpoint;
    try {
      await UnifiedPush.register(instance: _instance, vapid: vapid);
      endpoint = await pending.future.timeout(endpointTimeout);
    } on TimeoutException {
      throw const PushSetupException(PushFailure.timeout);
    } finally {
      _pendingEndpoint = null;
    }
    await _postEndpoint(api, endpoint);
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_kEnabled, true);
    await prefs.setString(_kVapid, vapid);
  }

  @override
  Future<void> disable(MailmuxApi api) async {
    final prefs = await SharedPreferences.getInstance();
    final old = prefs.getString(_kEndpoint);
    await prefs.setBool(_kEnabled, false);
    await prefs.remove(_kEndpoint);
    await UnifiedPush.unregister(_instance);
    if (old != null) await api.unsubscribePush(old);
  }
}
