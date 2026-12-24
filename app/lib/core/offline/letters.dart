import 'dart:convert';
import 'dart:math';

import 'package:flutter/foundation.dart';

import '../api/json.dart';

/// A random (version 4) UUID.
String newUuid() {
  final r = Random.secure();
  final b = [for (var i = 0; i < 16; i++) r.nextInt(256)];
  b[6] = b[6] & 0x0f | 0x40;
  b[8] = b[8] & 0x3f | 0x80;
  final h = [for (final x in b) x.toRadixString(16).padLeft(2, '0')].join();
  return '${h.substring(0, 8)}-${h.substring(8, 12)}-${h.substring(12, 16)}'
      '-${h.substring(16, 20)}-${h.substring(20)}';
}

/// Something the user wrote that the server does not have yet.
class Letter {
  const Letter({
    required this.id,
    required this.savedAt,
    required this.content,
    this.draftId,
    this.revision,
    this.send = false,
    this.sendAt,
    this.replaces = const [],
    this.tried = false,
  });

  /// Also the id the server knows the message by, so it goes out only once.
  final String id;
  final DateTime savedAt;

  /// As in `DraftSave`.
  final Json content;

  /// The draft on the server this is a later version of.
  final String? draftId;
  final int? revision;

  /// To be sent; otherwise a draft.
  final bool send;
  final DateTime? sendAt;

  /// Ids of earlier versions that may have reached the server.
  final List<String> replaces;

  /// This one may have reached the server.
  final bool tried;

  /// Back to a draft, to be edited. With a new id if this one may have
  /// arrived, so that the server can tell the two apart.
  Letter asDraft({List<String>? replaces}) => Letter(
    id: tried ? newUuid() : id,
    savedAt: savedAt,
    content: content,
    draftId: draftId,
    revision: revision,
    replaces: replaces ?? [...this.replaces, if (tried) id],
  );

  Letter asTried() => Letter(
    id: id,
    savedAt: savedAt,
    content: content,
    draftId: draftId,
    revision: revision,
    send: send,
    sendAt: sendAt,
    replaces: replaces,
    tried: true,
  );

  factory Letter.fromJson(Json j) => Letter(
    id: jString(j, 'id'),
    savedAt: jDate(j, 'saved_at') ?? DateTime.now(),
    content: asJson(j['content']),
    draftId: jStringOrNull(j, 'draft_id'),
    revision: j['revision'] as int?,
    send: j['send'] == true,
    sendAt: jDate(j, 'send_at'),
    replaces: jStringList(j, 'replaces'),
    tried: j['tried'] == true,
  );

  Json toJson() => {
    'id': id,
    'saved_at': savedAt.toUtc().toIso8601String(),
    'content': content,
    'draft_id': ?draftId,
    'revision': ?revision,
    if (send) 'send': true,
    'send_at': ?sendAt?.toUtc().toIso8601String(),
    if (replaces.isNotEmpty) 'replaces': replaces,
    if (tried) 'tried': true,
  };
}

/// Letters kept on this device until the server has them. They outlive an
/// ended session, for the user who wrote them; signing out drops them.
class Letters extends ChangeNotifier {
  Letters({Iterable<String> saved = const [], this._save}) {
    for (final s in saved) {
      try {
        final j = asJson(jsonDecode(s));
        final letter = Letter.fromJson(j);
        if (letter.id.isNotEmpty) {
          _all[letter.id] = (jString(j, 'user'), letter);
        }
      } on Exception {
        // Damaged.
      }
    }
  }

  /// Stores one letter, or removes it (null).
  final void Function(String id, String? json)? _save;
  final _all = <String, (String user, Letter letter)>{};

  /// In a composer now, which looks after them itself.
  final _open = <String>{};

  /// Refused by the server: not tried again until changed.
  final _refused = <String>{};

  /// Being sent right now.
  String? sending;

  /// Who is signed in.
  String user = '';

  /// Newest first.
  List<Letter> get all => [
    for (final (u, l) in _all.values)
      if (u == user) l,
  ]..sort((a, b) => b.savedAt.compareTo(a.savedAt));

  /// What the server should get now, oldest first.
  List<Letter> get due => [
    for (final l in all.reversed)
      if (!_open.contains(l.id) && !_refused.contains(l.id)) l,
  ];

  int get waiting => all.where((l) => l.send).length;

  bool isOpen(String id) => _open.contains(id);

  Letter? operator [](String id) => switch (_all[id]) {
    (final u, final l) when u == user => l,
    _ => null,
  };

  void put(Letter l) {
    _all[l.id] = (user, l);
    _refused.remove(l.id);
    _save?.call(l.id, jsonEncode({...l.toJson(), 'user': user}));
    notifyListeners();
  }

  void remove(String id) {
    if (_all.remove(id) == null) return;
    _refused.remove(id);
    _save?.call(id, null);
    notifyListeners();
  }

  void refuse(String id) {
    if (_refused.add(id)) notifyListeners();
  }

  /// Puts [next] in the place of [old].
  void replace(Letter old, Letter next) {
    if (next.id != old.id) remove(old.id);
    put(next);
  }

  /// Takes a letter back for editing, in a composer that [close]s it; null when it is being sent, or gone.
  Letter? take(String id) {
    final l = this[id];
    if (l == null || sending == id) return null;
    final d = l.send ? l.asDraft() : l;
    _open.add(d.id);
    replace(l, d);
    return d;
  }

  void open(String id) => _open.add(id);

  void close(String id) {
    if (_open.remove(id) && this[id] != null) notifyListeners();
  }

  void clear() {
    for (final id in [..._all.keys]) {
      _save?.call(id, null);
    }
    _all.clear();
    _refused.clear();
    notifyListeners();
  }
}
