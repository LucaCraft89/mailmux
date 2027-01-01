import 'dart:convert';

import 'package:flutter/foundation.dart';

import '../api/json.dart';

/// Changes to conversations made while the server was away, oldest first.
///
/// Each is a request to send again later, with the time (`as_of`) up to which
/// this device knew the mail, so that the server leaves alone what arrived
/// since. All of them set a state, so sending one twice does no harm.
class PendingActions extends ChangeNotifier {
  PendingActions({String? saved, this._save}) {
    try {
      final j = jsonDecode(saved ?? '[]');
      if (j is List) _items.addAll(j.whereType<Json>());
    } on FormatException {
      // Damaged: nothing to send.
    }
  }

  static const max = 1000;

  final void Function(String?)? _save;
  final _items = <Json>[];

  /// Being sent right now.
  bool sending = false;

  int get length => _items.length;
  bool get isEmpty => _items.isEmpty;
  Json? get first => _items.firstOrNull;

  /// [thread] is the conversation of a change to one message. [stays] says
  /// that a move leaves the conversation where it is (an Outlook category).
  void add(String path, Json body, {String? thread, bool stays = false}) {
    _items.add({
      'path': path,
      'body': body,
      'thread': ?thread,
      if (stays) 'stays': true,
    });
    if (_items.length > max) _items.removeAt(0);
    _changed();
  }

  void remove(Json item) {
    if (_items.remove(item)) _changed();
  }

  void clear() {
    if (_items.isEmpty) return;
    _items.clear();
    _changed();
  }

  void _changed() {
    _save?.call(_items.isEmpty ? null : jsonEncode(_items));
    notifyListeners();
  }

  /// The answer [json] to a GET as it will be once these have been sent.
  Object? overlay(String path, Map<String, String?>? query, Object? json) {
    if (_items.isEmpty || json is! List) return json;
    if (path == '/threads') return _threads(query ?? const {}, json);
    if (path.startsWith('/threads/')) {
      return _messages(Uri.decodeComponent(path.split('/').last), json);
    }
    return json;
  }

  List<Object?> _threads(Map<String, String?> query, List<Object?> rows) {
    final role = query['snoozed'] == 'true'
        ? 'snoozed'
        : query['starred'] == 'true'
        ? 'starred'
        : query['role'];
    return [
      for (final row in rows)
        if (row is! Json) row else ?_thread(role, {...row}),
    ];
  }

  Json? _thread(String? role, Json row) {
    final id = row['id'];
    String? place;
    bool? snoozed;
    for (final item in _items) {
      final body = asJson(item['body']);
      final flags = switch (item['path']) {
        '/threads/actions' => null,
        '/threads/snooze' => null,
        '/threads/mute' => null,
        '/threads/flags' =>
          (body['thread_ids'] as List? ?? const []).contains(id) ? true : false,
        final String p => p == '/threads/$id/flags' || item['thread'] == id,
        _ => null,
      };
      if (flags == true) {
        final one = item['thread'] != null;
        final unread = jInt(row, 'unread_count');
        switch (body['seen']) {
          case true:
            row['unread_count'] = one && unread > 0 ? unread - 1 : 0;
          case false:
            if (unread == 0) row['unread_count'] = 1;
        }
        if (body['flagged'] case final bool f) row['flagged'] = f;
      } else if (flags == null &&
          (body['thread_ids'] as List? ?? const []).contains(id)) {
        if (item['path'] == '/threads/snooze') {
          snoozed = body['until'] != null;
        } else if (item['path'] == '/threads/mute') {
          row['muted'] = body['muted'] == true;
          if (body['muted'] == true && role == 'inbox') place = 'archive';
        } else if (body['op'] == 'move' && item['stays'] != true) {
          place = 'elsewhere';
        } else if (const {
          'archive',
          'trash',
          'spam',
          'inbox',
        }.contains(body['op'])) {
          place = body['op'] as String;
        }
      }
    }
    if (role == 'inbox' && snoozed == true) return null;
    if (role == 'snoozed' && snoozed == false) return null;
    if (role == 'starred' && !jBool(row, 'flagged')) return null;
    final gone = switch (role) {
      'inbox' || 'archive' || 'trash' || 'spam' => place != role,
      'snoozed' => place != 'inbox',
      // A label, a folder, Sent: only these take a conversation out.
      _ => place == 'trash' || place == 'spam',
    };
    return place != null && gone ? null : row;
  }

  List<Object?> _messages(String thread, List<Object?> rows) {
    final out = [
      for (final r in rows) r is Json ? <String, dynamic>{...r} : r,
    ];
    final messages = out.whereType<Json>().toList(); // oldest first
    if (messages.isEmpty) return out;
    for (final item in _items) {
      final path = item['path'];
      final body = asJson(item['body']);
      final seen = body['seen'], flagged = body['flagged'];
      final whole =
          path == '/threads/$thread/flags' ||
          path == '/threads/flags' &&
              (body['thread_ids'] as List? ?? const []).contains(thread);
      for (final m in messages) {
        final newest = identical(m, messages.last);
        if (!whole && path != '/messages/${m['id']}/flags') continue;
        // As the server does: unread and starred go on the newest message.
        if (seen is bool && (!whole || seen || newest)) m['is_seen'] = seen;
        if (flagged is bool && (!whole || !flagged || newest)) {
          m['is_flagged'] = flagged;
        }
      }
    }
    return out;
  }
}
