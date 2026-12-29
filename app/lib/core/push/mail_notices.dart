import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../api/api_client.dart';
import '../api/api_error.dart';
import '../api/models.dart';

/// A tray that shows new mail, one notification per conversation.
abstract class NoticeTray {
  /// Without [alert] it makes no sound.
  Future<void> show(
    MailNotice n, {
    required bool alert,
    Uint8List? avatar,
    Uint8List? picture,
  });

  /// Whether the notification for [threadId] is still there.
  Future<bool> has(String threadId);

  Future<void> cancel(String threadId);

  /// The line that holds an account's notifications together, for all
  /// accounts in [all]; those without notifications lose it. [fresh] have
  /// just got theirs, which the system may not tell yet.
  Future<void> group(List<MailNotice> all, {List<MailNotice> fresh = const []});
}

/// The number of a conversation's notification. Its own, because Android
/// tells the buttons of notifications apart by it: with the same number the
/// one for this mail would act on another.
int noticeId(String threadId) {
  final hex = threadId.replaceAll('-', '');
  return int.tryParse(
        hex.substring(hex.length < 7 ? 0 : hex.length - 7),
        radix: 16,
      ) ??
      1;
}

/// Shows whom new mail is from. The push says only how many messages there
/// are; the rest comes from the server.
class MailNotices {
  MailNotices(
    this._api,
    this._tray,
    this._prefs, {
    this.pictures = true,
    this.most,
  });
  final MailmuxApi _api;
  final NoticeTray _tray;
  final SharedPreferences _prefs;

  /// Whether the tray shows pictures.
  final bool pictures;

  /// How many to show at once; for more, [onPush] leaves it at how many.
  final int? most;

  /// What there has been a notification for: `<thread> <message>`.
  static const shownKey = 'push.android.shown';
  static const _patience = Duration(seconds: 15);

  @visibleForTesting
  static Duration retry = const Duration(seconds: 3);

  Map<String, String> _shown() => {
    for (final s in _prefs.getStringList(shownKey) ?? const <String>[])
      if (s.split(' ') case [final thread, final message]) thread: message,
  };

  Future<void> _save(List<MailNotice> list) => _prefs.setStringList(shownKey, [
    for (final n in list) '${n.threadId} ${n.messageId}',
  ]);

  Future<List<MailNotice>> _fetch() => _api.mailNotices().timeout(_patience);

  /// Asks the server. A phone that has just woken up or changed networks may
  /// not get through at once.
  static Future<T> awake<T>(Future<T> Function() ask) async {
    for (var left = 2; ; left--) {
      try {
        return await ask().timeout(_patience);
      } on ApiException catch (e) {
        if (left == 0 || e.statusCode != 0) rethrow;
      } on TimeoutException {
        if (left == 0) rethrow;
      }
      await Future<void>.delayed(retry);
    }
  }

  /// Mail from before notifications were turned on gets none.
  Future<void> start() async {
    if (_prefs.getStringList(shownKey) == null) await _save(await _fetch());
  }

  /// The user sees what is there now: no notifications for it.
  Future<void> skip() async => _save(await _fetch());

  /// After a push about new mail. False if the server did not say what is
  /// new, or for more than [most].
  Future<bool> onPush() async {
    final List<MailNotice> list;
    try {
      list = await awake(_api.mailNotices);
    } catch (e) {
      debugPrint('what the new mail is did not come: $e');
      return false;
    }
    // The other engine may have written since.
    await _prefs.reload();
    final shown = _shown();
    final fresh = [
      for (final n in list.reversed)
        if (shown[n.threadId] != n.messageId) n,
    ];
    await _save(list);
    await _clear(shown.keys, list);
    if (most case final most? when fresh.length > most) return false;
    // At once, the pictures when they are there. One sound for all.
    for (final n in fresh) {
      await _tray.show(n, alert: n == fresh.last);
    }
    await _tray.group(list, fresh: fresh);
    if (pictures) await Future.wait(fresh.map(_addPictures));
    return true;
  }

  /// Takes away what has been read or moved since.
  Future<void> tidy() async {
    await _prefs.reload();
    final shown = _shown();
    if (shown.isEmpty) return;
    final list = await _fetch();
    await _clear(shown.keys, list);
    // What came just now is left for its push.
    await _save([
      for (final n in list)
        if (shown[n.threadId] == n.messageId) n,
    ]);
    await _tray.group(list);
  }

  Future<void> _clear(Iterable<String> shown, List<MailNotice> list) async {
    final still = {for (final n in list) n.threadId};
    for (final thread in shown) {
      if (!still.contains(thread)) await _tray.cancel(thread);
    }
  }

  Future<void> _addPictures(MailNotice n) async {
    Future<Uint8List?> get(Future<Uint8List?> Function() from) async {
      try {
        return await from().timeout(_patience);
      } catch (_) {
        return null;
      }
    }

    final (avatar, picture) = await (
      get(
        () => _api.avatar(n.fromAddr, verified: n.senderVerified && !n.risky),
      ),
      get(
        () async => n.picture == null || n.risky
            ? null
            : await _api.attachmentThumbnail(n.messageId, n.picture!),
      ),
    ).wait;
    if (avatar == null && picture == null) return;
    // Swiped away in the meantime: it stays away.
    if (!await _tray.has(n.threadId)) return;
    await _tray.show(n, alert: false, avatar: avatar, picture: picture);
  }
}
