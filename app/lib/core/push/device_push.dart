import 'dart:convert';

import 'package:flutter/foundation.dart';

import '../api/api_client.dart';
import '../api/models.dart' show MailNotice;
import 'device_push_io.dart'
    if (dart.library.js_interop) 'device_push_web.dart'
    as impl;

/// Why turning notifications on failed.
enum PushFailure {
  /// This platform or browser cannot receive push.
  unsupported,

  /// The user (or browser policy) blocked notifications.
  permissionDenied,

  /// Android: the server is too old for a connection of the app's own.
  oldServer,

  /// The distributor never answered with an endpoint.
  timeout,

  /// The user picked no app to deliver them.
  cancelled,

  /// Anything else; see [PushSetupException.detail].
  failed,
}

/// An app that can deliver notifications (a UnifiedPush distributor).
class PushApp {
  const PushApp(this.id, this.name);
  final String id;
  final String name;

  /// Mailmux itself, with a connection to the server.
  static const own = PushApp('', 'Mailmux');
}

/// How notifications reach this phone.
class PushWay {
  const PushWay({this.app, this.restricted = false, this.autostart = false});

  /// The app that delivers them. Null: Mailmux itself.
  final PushApp? app;

  /// Android lets Mailmux sleep to save the battery, so they can be late.
  final bool restricted;

  /// The phone has a list of apps that may start by themselves (Xiaomi).
  final bool autostart;
}

/// A [DevicePush] with more than one way for notifications.
abstract interface class PushWays {
  Future<PushWay> way();

  /// Whether an app is installed that can deliver them as well.
  Future<bool> otherApps();
  Future<void> askUnrestricted();
  Future<void> openAutostart();
}

/// Null when the user picked none.
typedef ChoosePushApp = Future<PushApp?> Function(List<PushApp> apps);

class PushSetupException implements Exception {
  const PushSetupException(this.reason, [this.detail]);
  final PushFailure reason;
  final String? detail;

  @override
  String toString() => 'PushSetupException($reason, $detail)';
}

/// Push notifications for this device:
/// * web: a service worker (`web/push_sw.js`) plus the Push API;
/// * Android: a connection of the app's own ([PushWays]), or UnifiedPush (a
///   distributor app delivers Web Push messages);
/// * Linux and Windows: the app itself, from its live connection;
/// * elsewhere: unsupported (the app updates live while it is open).
abstract class DevicePush {
  /// Whether this device can receive push at all.
  bool get isSupported;

  /// Whether this device is currently subscribed.
  Future<bool> isEnabled();

  /// Asks for permission, subscribes and registers with the server.
  /// Throws [PushSetupException] (or an `ApiException`).
  /// With several apps to deliver them, [choose] picks one; without it the
  /// first is taken.
  Future<void> enable(MailmuxApi api, {ChoosePushApp? choose});

  /// Unsubscribes locally and tells the server.
  Future<void> disable(MailmuxApi api);

  factory DevicePush.platform() => impl.createDevicePush();
}

/// Used where push is not available.
class UnsupportedDevicePush implements DevicePush {
  const UnsupportedDevicePush();

  @override
  bool get isSupported => false;

  @override
  Future<bool> isEnabled() async => false;

  @override
  Future<void> enable(MailmuxApi api, {ChoosePushApp? choose}) async =>
      throw const PushSetupException(PushFailure.unsupported);

  @override
  Future<void> disable(MailmuxApi api) async {}
}

/// Called from `main` before `runApp`. Returns true when the process was
/// started only to handle a push in the background (Android), in which case
/// no UI should be started.
Future<bool> initPushBeforeRunApp(List<String> args) =>
    impl.initPushBeforeRunApp(args);

/// On Android: takes away the notifications for mail that has been read or
/// moved since.
Future<void> tidyMailNotices(MailmuxApi api) => impl.tidyMailNotices(api);

/// An answer written in a notification that did not get to the server, or
/// not for certain: [clientId] is what it was sent as.
typedef UnsentReply = ({String messageId, String text, String clientId});

typedef OpenedNotice = ({
  String? account,
  String? threadId,
  String subject,
  UnsentReply? reply,
  String? show,
});

/// What the notification that was tapped is for, until the app shows it: a
/// conversation, or without one the inbox of an account. From the app's icon:
/// `show` is `search` or `starred`.
final openedNotice = ValueNotifier<OpenedNotice?>(null);

/// Has the app show what the [payload] of a notification is for.
void openNotice(String? payload) {
  if (payload == null) return;
  try {
    final j = jsonDecode(payload) as Map<String, dynamic>;
    openedNotice.value = (
      account: j['account'] as String?,
      threadId: j['thread'] as String?,
      subject: j['subject'] as String? ?? '',
      reply: switch (j) {
        {
          'message': final String message,
          'reply': final String text,
          'client': final String client,
        } =>
          (messageId: message, text: text, clientId: client),
        _ => null,
      },
      show: j['show'] as String?,
    );
  } catch (_) {
    // One without a conversation just opens the app.
  }
}

/// The payload of a notification about [n].
String noticePayload(MailNotice n) => jsonEncode({
  'thread': n.threadId,
  'account': n.accountId,
  'message': n.messageId,
  'subject': n.subject,
});

/// Preference: notifications about new mail show sender and subject (yes
/// unless false).
const noticeDetailsKey = 'push.android.details';
