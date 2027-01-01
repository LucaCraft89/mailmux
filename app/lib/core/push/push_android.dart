import 'dart:async';
import 'dart:convert';
import 'dart:ui' show DartPluginRegistrant;

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_local_notifications/flutter_local_notifications.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:unifiedpush/unifiedpush.dart';

import '../../features/compose/quick_reply.dart';
import '../../l10n/l10n.dart';
import '../api/api_client.dart';
import '../api/api_error.dart';
import '../api/models.dart';
import '../home_widget/home_widget_io.dart';
import '../platform/platform_info.dart';
import '../offline/letters.dart' show newUuid;
import '../storage/credential_store.dart';
import '../widgets/sender_avatar.dart' show initialOf, letterColors;
import 'mail_notices.dart';
import 'device_push.dart';
import 'push_messages.dart';
import 'push_strings.dart';

// Android push through UnifiedPush: a distributor app (ntfy, NextPush, a
// FCM-backed embedded distributor, ...) holds the connection and hands us
// Web Push messages, already decrypted with the key set it generated for this
// registration. We show them with flutter_local_notifications.
// Or without such an app: `ConnectionService.kt` keeps a connection to the
// user's server and starts [connectionMain] for what comes in.
// In the background `MailPushService` starts `main` in a headless engine with
// `--unifiedpush-bg`. New mail is then fetched from the server, so that the
// push itself says nothing about it.

const _instance = 'mailmux';
const _kEnabled = 'push.android.enabled';
const _kEndpoint = 'push.android.endpoint';
const _kVapid = 'push.android.vapid';

/// Whether Mailmux keeps the connection itself.
const _kOwn = 'push.android.own';
const _connection = MethodChannel('mailmux/connection');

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
    if (!background && (prefs.getBool(_kEnabled) ?? false)) {
      await _ensureNotifications();
      final launch = await _notifications.getNotificationAppLaunchDetails();
      if (launch?.didNotificationLaunchApp ?? false) {
        _onTapped(launch!.notificationResponse);
      }
    }
    if (!background &&
        (prefs.getBool(_kEnabled) ?? false) &&
        (prefs.getBool(_kOwn) ?? false)) {
      await _connection.invokeMethod<void>('check');
      return false;
    }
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

Future<void> _ensureNotifications() async {
  if (_notificationsReady) return;
  await _notifications.initialize(
    settings: const InitializationSettings(
      android: AndroidInitializationSettings('ic_notification'),
    ),
    onDidReceiveNotificationResponse: _onTapped,
    onDidReceiveBackgroundNotificationResponse: onNoticeButton,
  );
  _notificationsReady = true;
}

void _onTapped(NotificationResponse? r) {
  if (r?.actionId == null) openNotice(r?.payload);
}

const _reply = 'reply';
const _archive = 'archive';
const _star = 'star';
const _read = 'read';

/// A button of a notification, in an engine of its own.
@pragma('vm:entry-point')
Future<void> onNoticeButton(NotificationResponse r) async {
  DartPluginRegistrant.ensureInitialized();
  try {
    await _ensureNotifications();
    final j = jsonDecode(r.payload ?? '') as Map<String, dynamic>;
    final thread = j['thread'] as String;
    final tray = _AndroidTray();
    final account = j['account'] as String;
    if (r.actionId == _reply) {
      return await _sendReply(tray, account, thread, j, r.input ?? '');
    }
    await tray.closeEmptyGroup(account, thread);
    final api = await _storedApi();
    if (api == null) return;
    try {
      switch (r.actionId) {
        case _archive:
          await api.threadActions([thread], ThreadOp.archive);
        case _star:
          await api.setThreadFlags(thread, flagged: true);
        case _read:
          await api.setThreadFlags(thread, seen: true);
      }
    } on ApiException {
      await _show(
        PushNotice(
          title: j['subject'] as String,
          body: deviceStrings().pushButtonFailed,
          tag: 'mailmux-failed',
          renotify: true,
        ),
        id: noticeId(thread),
        payload: r.payload,
      );
    }
  } catch (e) {
    debugPrint('notification button failed: $e');
  }
}

/// While it is on its way its notification holds the text, also if the
/// system ends the app: tapped, it opens the answer in the composer.
Future<void> _sendReply(
  _AndroidTray tray,
  String account,
  String thread,
  Map<String, dynamic> j,
  String text,
) async {
  final l = deviceStrings();
  final client = newUuid();
  final payload = jsonEncode({...j, 'reply': text, 'client': client});
  final subject = j['subject'] as String;
  await tray.answered(thread, subject, l.pushReplySending, payload);
  await tray.closeEmptyGroup(account, thread);
  final api = await _storedApi();
  try {
    if (api == null) throw StateError('signed out');
    await sendQuickReply(
      api,
      threadId: thread,
      messageId: j['message'] as String,
      text: text.trim(),
      clientId: client,
      l: l,
      get: MailNotices.awake,
    );
    // Android keeps an answered notification that is cancelled before the
    // change of it has been drawn: this one ends by itself.
    await tray.answered(
      thread,
      subject,
      l.pushReplySent,
      jsonEncode(j),
      ends: const Duration(seconds: 5),
    );
    // No harm if it stays unread.
    await api.setThreadFlags(thread, seen: true).catchError((_) {});
  } catch (e) {
    debugPrint('answer from the notification: $e');
    // One of its own, which stays when the conversation is read elsewhere.
    await _show(
      PushNotice(
        title: subject,
        body: l.pushReplyFailed,
        tag: 'mailmux-reply',
        renotify: true,
      ),
      id: noticeId(thread),
      payload: payload,
    );
    await tray.answered(
      thread,
      subject,
      l.pushReplyFailed,
      payload,
      ends: const Duration(seconds: 5),
    );
  }
}

/// New mail as notifications: whom it is from, what it is about, buttons.
class _AndroidTray implements NoticeTray {
  static const _groupId = 2;
  static const _pictures = MethodChannel('mailmux/notice_pictures');

  static String _tag(String thread) => 'mail:$thread';
  static String _groupTag(String account) => 'mail-group:$account';

  final _l = deviceStrings();

  Future<AndroidBitmap<Object>?> _avatar(MailNotice n, Uint8List? png) async {
    final (bg, fg) = letterColors(n.fromAddr, Brightness.light);
    try {
      final drawn = await _pictures.invokeMethod<Uint8List>('avatar', {
        'picture': png,
        'letter': initialOf(n.fromName, n.fromAddr),
        'background': bg.toARGB32(),
        'foreground': fg.toARGB32(),
      });
      return drawn == null ? null : ByteArrayAndroidBitmap(drawn);
    } catch (e) {
      debugPrint('no picture of the sender: $e');
      return null;
    }
  }

  AndroidNotificationDetails _details(
    MailNotice n, {
    required String tag,
    required StyleInformation style,
    bool alert = false,
    bool summary = false,
    AndroidBitmap<Object>? avatar,
    List<AndroidNotificationAction>? actions,
  }) => AndroidNotificationDetails(
    'mail',
    _l.pushChannelName,
    channelDescription: _l.pushMailChannelDescription,
    importance: Importance.high,
    priority: Priority.high,
    tag: tag,
    silent: !alert,
    color: const Color(0xFF228B22),
    category: AndroidNotificationCategory.email,
    groupKey: n.accountId,
    setAsGroupSummary: summary,
    groupAlertBehavior: GroupAlertBehavior.children,
    subText: n.account,
    when: n.date?.millisecondsSinceEpoch,
    largeIcon: avatar,
    styleInformation: style,
    actions: actions,
  );

  @override
  Future<void> show(
    MailNotice n, {
    required bool alert,
    Uint8List? avatar,
    Uint8List? picture,
  }) async {
    final subject = _l.subjectOf(n.subject, n.snippet);
    final line = n.snippet.isEmpty ? subject : '$subject · ${n.snippet}';
    final face = await _avatar(n, avatar);
    const esc = HtmlEscape(HtmlEscapeMode.element);
    await _notifications.show(
      id: noticeId(n.threadId),
      title: n.sender,
      body: line,
      payload: noticePayload(n),
      notificationDetails: NotificationDetails(
        android: _details(
          n,
          tag: _tag(n.threadId),
          alert: alert,
          avatar: face,
          style: picture != null
              ? BigPictureStyleInformation(
                  ByteArrayAndroidBitmap(picture),
                  contentTitle: n.sender,
                  summaryText: line,
                )
              : BigTextStyleInformation(
                  '<b>${esc.convert(subject)}</b><br>${esc.convert(n.snippet)}',
                  htmlFormatBigText: true,
                ),
          actions: [
            // There is room for three.
            if (!n.risky && takesReplies(n.fromAddr))
              AndroidNotificationAction(
                _reply,
                _l.reply,
                semanticAction: SemanticAction.reply,
                // [_sendReply] takes it away.
                cancelNotification: false,
                inputs: [AndroidNotificationActionInput(label: _l.reply)],
              )
            else
              AndroidNotificationAction(
                _read,
                _l.actionMarkRead,
                semanticAction: SemanticAction.markAsRead,
              ),
            AndroidNotificationAction(_archive, _l.actionArchive),
            AndroidNotificationAction(_star, _l.star),
          ],
        ),
      ),
    );
  }

  Future<Set<String>> _tags() async => {
    for (final n in await _notifications.getActiveNotifications()) ?n.tag,
  };

  @override
  Future<bool> has(String threadId) async =>
      (await _tags()).contains(_tag(threadId));

  @override
  Future<void> cancel(String threadId) =>
      _notifications.cancel(id: noticeId(threadId), tag: _tag(threadId));

  @override
  Future<void> group(
    List<MailNotice> all, {
    List<MailNotice> fresh = const [],
  }) async {
    final there = {...await _tags(), for (final n in fresh) _tag(n.threadId)};
    final by = <String, List<MailNotice>>{};
    for (final n in all) {
      if (there.contains(_tag(n.threadId))) {
        (by[n.accountId] ??= []).add(n);
      }
    }
    for (final tag in there) {
      if (tag.startsWith('mail-group:') &&
          !by.keys.map(_groupTag).contains(tag)) {
        await _notifications.cancel(id: _groupId, tag: tag);
      }
    }
    for (final list in by.values) {
      final first = list.first;
      await _notifications.show(
        id: _groupId,
        title: _l.pushNewMessages(list.length),
        body: list.map((n) => n.sender).toSet().join(', '),
        notificationDetails: NotificationDetails(
          android: _details(
            first,
            tag: _groupTag(first.accountId),
            summary: true,
            style: InboxStyleInformation([
              for (final n in list) '${n.sender}  ${n.subject}',
            ]),
          ),
        ),
        payload: jsonEncode({'account': first.accountId}),
      );
    }
  }

  /// In place of the mail that was answered: how that goes. Outside of the
  /// group, which would take it along when it goes.
  Future<void> answered(
    String thread,
    String subject,
    String body,
    String payload, {
    Duration? ends,
  }) => _notifications.show(
    id: noticeId(thread),
    title: subject.isEmpty ? _l.noSubject : subject,
    body: body,
    payload: payload,
    notificationDetails: NotificationDetails(
      android: AndroidNotificationDetails(
        'mail',
        _l.pushChannelName,
        channelDescription: _l.pushMailChannelDescription,
        importance: Importance.high,
        priority: Priority.high,
        tag: _tag(thread),
        silent: true,
        timeoutAfter: ends?.inMilliseconds,
        color: const Color(0xFF228B22),
        category: AndroidNotificationCategory.email,
      ),
    ),
  );

  /// After [gone] went with its button: an empty group goes as well.
  Future<void> closeEmptyGroup(String account, String gone) async {
    final left = (await _notifications.getActiveNotifications()).any(
      (n) =>
          n.groupKey == account &&
          (n.tag?.startsWith('mail:') ?? false) &&
          n.tag != _tag(gone),
    );
    if (!left) {
      await _notifications.cancel(id: _groupId, tag: _groupTag(account));
    }
  }
}

Future<void> tidyAndroidNotices(MailmuxApi api) async {
  final prefs = await SharedPreferences.getInstance();
  if (!(prefs.getBool(_kEnabled) ?? false)) return;
  try {
    await _ensureNotifications();
    await MailNotices(api, _AndroidTray(), prefs).tidy();
  } catch (_) {
    // Offline: the next change tries again.
  }
}

/// Shows new mail for what it is; false if it cannot.
@visibleForTesting
Future<bool> showNewMail() async {
  final prefs = await SharedPreferences.getInstance();
  await prefs.reload();
  if (prefs.getBool(noticeDetailsKey) == false) return false;
  final api = await _storedApi();
  if (api == null) return false;
  return MailNotices(api, _AndroidTray(), prefs).onPush();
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
    // Mailmux took over from that app.
    if (prefs.getBool(_kOwn) ?? false) return;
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
  unawaited(_showPush(message.content));
}

Future<void> _showPush(Uint8List content) async {
  final notice = noticeForBytes(content, devicePushStrings());
  if (notice == null) return;
  final widget = notice.tag == PushNotice.newMailTag
      ? _refreshWidget()
      : Future.value(true);
  try {
    await _ensureNotifications();
    if (notice.tag == PushNotice.newMailTag && await showNewMail()) return;
    await _show(notice);
  } catch (e) {
    debugPrint('notification failed: $e');
  } finally {
    // The engine may end with this.
    await widget;
  }
}

Future<bool> _refreshWidget() async {
  try {
    final api = await _storedApi();
    if (api != null) return await homeWidget()?.refresh(api) ?? true;
    await homeWidget()?.clear();
    return true;
  } catch (e) {
    debugPrint('home screen widget: $e');
    return false;
  }
}

/// What `Headless.kt` starts, without a window: `ask` for where to listen,
/// `show` with a push, or `widget` for the one on the home screen.
@pragma('vm:entry-point')
Future<void> connectionMain(List<String> args) async {
  WidgetsFlutterBinding.ensureInitialized();
  DartPluginRegistrant.ensureInitialized();
  Object? answer;
  try {
    switch (args) {
      case ['ask']:
        final api = await _storedApi();
        answer = {'url': api?.pushListenUrl.toString(), 'token': api?.token};
      case ['show', final push]:
        await _showPush(utf8.encode(push));
      case ['widget']:
        answer = await _refreshWidget();
    }
  } catch (e) {
    debugPrint('connection: $e');
  }
  await const MethodChannel('mailmux/connection_app')
      .invokeMethod<void>('done', answer);
}

Future<void> _show(PushNotice notice, {int id = 0, String? payload}) {
  final l = deviceStrings();
  return _notifications.show(
    // One notification per tag: they replace each other.
    id: id,
    title: notice.title,
    body: notice.body,
    payload: payload,
    notificationDetails: NotificationDetails(
      android: AndroidNotificationDetails(
        'mailmux',
        l.pushOtherChannelName,
        channelDescription: l.pushChannelDescription,
        tag: notice.tag,
        onlyAlertOnce: !notice.renotify,
        color: const Color(0xFF228B22),
        category: AndroidNotificationCategory.email,
      ),
    ),
  );
}

Future<String> _appName(String id) async {
  const apps = MethodChannel('mailmux/apps');
  return await apps.invokeMethod<String>('name', id) ?? id;
}

class AndroidDevicePush implements DevicePush, PushWays {
  static const endpointTimeout = Duration(seconds: 30);

  @override
  bool get isSupported => true;

  @override
  Future<bool> isEnabled() async {
    final prefs = await SharedPreferences.getInstance();
    if (!(prefs.getBool(_kEnabled) ?? false)) return false;
    if (prefs.getBool(_kOwn) ?? false) return true;
    return await UnifiedPush.getDistributor() != null;
  }

  @override
  Future<PushWay> way() async {
    final prefs = await SharedPreferences.getInstance();
    final app = (prefs.getBool(_kOwn) ?? false)
        ? null
        : await UnifiedPush.getDistributor();
    if (app != null) return PushWay(app: PushApp(app, await _appName(app)));
    return PushWay(
      restricted: await _connection.invokeMethod<bool>('unrestricted') == false,
      autostart: await _connection.invokeMethod<bool>('has_autostart') == true,
    );
  }

  @override
  Future<void> askUnrestricted() =>
      _connection.invokeMethod<void>('ask_unrestricted');

  @override
  Future<void> openAutostart() => _connection.invokeMethod<void>('autostart');

  @override
  Future<bool> otherApps() async =>
      (await UnifiedPush.getDistributors()).isNotEmpty;

  /// Again for the same way, for the start of the app; or as [choose] says.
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
    final prefs = await SharedPreferences.getInstance();
    String? app;
    if (choose == null && await isEnabled()) {
      if (!(prefs.getBool(_kOwn) ?? false)) {
        app = await UnifiedPush.getDistributor();
      }
    } else if (choose != null) {
      final others = await UnifiedPush.getDistributors();
      if (others.isNotEmpty) {
        final picked = await choose([
          PushApp.own,
          for (final id in others) PushApp(id, await _appName(id)),
        ]);
        if (picked == null) {
          throw const PushSetupException(PushFailure.cancelled);
        }
        if (picked != PushApp.own) app = picked.id;
      }
    }
    if (app == null) {
      await _keepConnection(api, prefs);
    } else {
      await _useApp(api, prefs, app);
    }
    try {
      await MailNotices(api, _AndroidTray(), prefs).start();
    } catch (_) {
      // An older server: the notifications say how many there are.
    }
  }

  Future<void> _keepConnection(MailmuxApi api, SharedPreferences prefs) async {
    try {
      await api.subscribePushApp(deviceName());
    } on NotFoundException {
      throw const PushSetupException(PushFailure.oldServer);
    }
    final before = prefs.getString(_kEndpoint);
    await prefs.setBool(_kOwn, true);
    await prefs.setBool(_kEnabled, true);
    await _connection.invokeMethod<void>('on');
    if (before == null) return;
    await prefs.remove(_kEndpoint);
    try {
      await UnifiedPush.unregister(_instance);
      await api.unsubscribePush(before);
    } catch (e) {
      debugPrint('the app before this one: $e');
    }
  }

  Future<void> _useApp(
    MailmuxApi api,
    SharedPreferences prefs,
    String app,
  ) async {
    final String vapid;
    try {
      vapid = await api.pushVapidKey();
    } on NotFoundException {
      throw const PushSetupException(PushFailure.unsupported, 'server');
    }
    if (await UnifiedPush.getDistributor() != app) {
      await UnifiedPush.saveDistributor(app);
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
    final own = prefs.getBool(_kOwn) ?? false;
    await prefs.setBool(_kOwn, false);
    await prefs.setBool(_kEnabled, true);
    await prefs.setString(_kVapid, vapid);
    if (own) await _endConnection(api);
  }

  Future<void> _endConnection(MailmuxApi api) async {
    await _connection.invokeMethod<void>('off');
    await api.unsubscribePushApp();
  }

  @override
  Future<void> disable(MailmuxApi api) async {
    final prefs = await SharedPreferences.getInstance();
    final old = prefs.getString(_kEndpoint);
    await prefs.setBool(_kEnabled, false);
    await prefs.remove(_kEndpoint);
    await prefs.remove(MailNotices.shownKey);
    if (prefs.getBool(_kOwn) ?? false) {
      await prefs.remove(_kOwn);
      return _endConnection(api);
    }
    await UnifiedPush.unregister(_instance);
    if (old != null) await api.unsubscribePush(old);
  }
}
