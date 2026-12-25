import 'dart:convert';
import 'dart:typed_data';

/// Pure Dart helpers shared by the web and Android push code (and tested
/// without a browser or device).

/// Notification texts, so Android can pass localised strings while the web
/// service worker (`web/push_sw.js`) mirrors [PushStrings.english].
class PushStrings {
  const PushStrings({
    required this.title,
    required this.newMessages,
    required this.needsReauth,
    required this.test,
    required this.snoozeEnded,
    required this.noAnswer,
    required this.approvalNeeded,
    required this.digestReady,
    required this.notSent,
    required this.diskLow,
    required this.diskFull,
    required this.newLogin,
  });

  final String title;
  final String Function(int count) newMessages;
  final String needsReauth;
  final String test;
  final String Function(int count) snoozeEnded;
  final String Function(int count) noAnswer;
  final String approvalNeeded;
  final String digestReady;
  final String notSent;
  final String diskLow;
  final String diskFull;
  final String newLogin;

  /// Keep in sync with `web/push_sw.js`.
  static final english = PushStrings(
    title: 'Mailmux',
    newMessages: (n) => n == 1 ? '1 new message' : '$n new messages',
    needsReauth: 'An account needs to be reconnected',
    test: 'Notifications are working',
    snoozeEnded: (n) => n == 1
        ? 'A snoozed conversation is back'
        : '$n snoozed conversations are back',
    noAnswer: (n) => n == 1
        ? 'A message has had no answer'
        : '$n messages have had no answer',
    approvalNeeded: 'An assistant asks for your approval',
    digestReady: 'Your mail digest is ready',
    notSent: 'A message was not sent',
    diskLow: "The server's disk is filling up",
    diskFull: "The server's disk is full: no new mail",
    newLogin: 'New sign-in to your Mailmux account',
  );
}

/// What to show for one push payload.
class PushNotice {
  const PushNotice({
    required this.title,
    required this.body,
    required this.tag,
    this.renotify = false,
  });

  final String title;
  final String body;

  /// Notifications with the same tag replace each other.
  final String tag;

  /// Alert again when replacing a notification with the same tag.
  final bool renotify;

  static const newMailTag = 'mailmux-new-mail';
  static const reauthTag = 'mailmux-reauth';
  static const testTag = 'mailmux-test';
  static const snoozeTag = 'mailmux-snooze';
  static const noAnswerTag = 'mailmux-no-answer';
  static const approvalTag = 'mailmux-approval';
  static const digestTag = 'mailmux-digest';
  static const notSentTag = 'mailmux-not-sent';
  static const diskTag = 'mailmux-disk';
  static const loginTag = 'mailmux-login';

  @override
  bool operator ==(Object other) =>
      other is PushNotice &&
      other.title == title &&
      other.body == body &&
      other.tag == tag &&
      other.renotify == renotify;

  @override
  int get hashCode => Object.hash(title, body, tag, renotify);

  @override
  String toString() => 'PushNotice($title, $body, $tag, $renotify)';
}

/// Maps a decoded push payload (docs/dev/api.md, "Push") to a notification, or
/// null for unknown types. Payloads are content-free: never a subject or
/// sender.
PushNotice? noticeForPayload(Object? payload, PushStrings s) {
  if (payload is! Map) return null;
  switch (payload['type']) {
    case 'new_mail':
      final c = payload['count'];
      final n = c is num && c >= 1 ? c.toInt() : 1;
      return PushNotice(
        title: s.title,
        body: s.newMessages(n),
        tag: PushNotice.newMailTag,
        renotify: true,
      );
    case 'snooze_ended':
      final c = payload['count'];
      final n = c is num && c >= 1 ? c.toInt() : 1;
      return PushNotice(
        title: s.title,
        body: s.snoozeEnded(n),
        tag: PushNotice.snoozeTag,
      );
    case 'no_answer':
      final c = payload['count'];
      final n = c is num && c >= 1 ? c.toInt() : 1;
      return PushNotice(
        title: s.title,
        body: s.noAnswer(n),
        tag: PushNotice.noAnswerTag,
        renotify: true,
      );
    case 'account_needs_reauth':
      return PushNotice(
        title: s.title,
        body: s.needsReauth,
        tag: PushNotice.reauthTag,
      );
    case 'digest_ready':
      return PushNotice(
        title: s.title,
        body: s.digestReady,
        tag: PushNotice.digestTag,
      );
    case 'not_sent':
      return PushNotice(
        title: s.title,
        body: s.notSent,
        tag: PushNotice.notSentTag,
        renotify: true,
      );
    case 'disk_space':
      return PushNotice(
        title: s.title,
        body: payload['full'] == true ? s.diskFull : s.diskLow,
        tag: PushNotice.diskTag,
        renotify: true,
      );
    case 'approval_needed':
      return PushNotice(
        title: s.title,
        body: s.approvalNeeded,
        tag: PushNotice.approvalTag,
        renotify: true,
      );
    case 'new_login':
      return PushNotice(
        title: s.title,
        body: s.newLogin,
        tag: PushNotice.loginTag,
        renotify: true,
      );
    case 'test':
      return PushNotice(title: s.title, body: s.test, tag: PushNotice.testTag);
  }
  return null;
}

/// [noticeForPayload] for raw (already decrypted) payload bytes.
PushNotice? noticeForBytes(List<int> bytes, PushStrings s) {
  try {
    return noticeForPayload(jsonDecode(utf8.decode(bytes)), s);
  } on FormatException {
    return null;
  }
}

/// Best-effort "Chrome on Windows" from a browser user agent.
String describeUserAgent(String ua) {
  final browser = ua.contains('Edg/')
      ? 'Edge'
      : ua.contains('OPR/')
      ? 'Opera'
      : ua.contains('Firefox/')
      ? 'Firefox'
      : ua.contains('Chrome/') || ua.contains('CriOS/')
      ? 'Chrome'
      : ua.contains('Safari/')
      ? 'Safari'
      : 'Browser';
  final os = ua.contains('Android')
      ? 'Android'
      : ua.contains('iPhone')
      ? 'iPhone'
      : ua.contains('iPad')
      ? 'iPad'
      : ua.contains('Windows')
      ? 'Windows'
      : ua.contains('CrOS')
      ? 'ChromeOS'
      : ua.contains('Mac OS X') || ua.contains('Macintosh')
      ? 'macOS'
      : ua.contains('Linux')
      ? 'Linux'
      : null;
  return os == null ? browser : '$browser on $os';
}

/// Decodes base64url with or without padding.
Uint8List base64UrlDecodeLoose(String s) {
  final t = s.trim();
  return base64Url.decode(t.padRight((t.length + 3) ~/ 4 * 4, '='));
}

/// base64url without padding, as Web Push keys are usually written.
String base64UrlNoPad(List<int> bytes) =>
    base64Url.encode(bytes).replaceAll('=', '');
