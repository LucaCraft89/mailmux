import 'dart:async';
import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../features/auth/session_controller.dart';
import '../../features/theme/theme_controller.dart';
import '../api/api_error.dart';
import '../api/json.dart';
import '../time_zone/time_zone.dart';

/// The synced UI preferences as this client sees them: the server's document
/// with any changes not yet sent laid over it.
class UiPrefs {
  const UiPrefs({this.revision = 0, this.doc = const {}, this.loaded = false});

  /// Server revision the document is based on (0: never changed).
  final int revision;
  final Json doc;

  /// Fetched from the server since sign-in (false: cached copy only).
  final bool loaded;

  /// The value at [path] (`['sending', 'undo_secs']`), or null.
  Object? at(List<String> path) {
    Object? v = doc;
    for (final k in path) {
      if (v is! Map<String, dynamic>) return null;
      v = v[k];
    }
    return v;
  }
}

/// RFC 7396 JSON merge patch, as the server applies it.
Object? mergePatch(Object? target, Object? patch) {
  if (patch is! Map<String, dynamic>) return patch;
  final out = <String, dynamic>{if (target is Map<String, dynamic>) ...target};
  for (final e in patch.entries) {
    if (e.value == null) {
      out.remove(e.key);
    } else {
      out[e.key] = mergePatch(out[e.key], e.value);
    }
  }
  return out;
}

/// Lays [newer] over [older], keeping nulls (removals) for the server.
Json combinePatches(Json older, Json newer) {
  final out = <String, dynamic>{...older};
  for (final e in newer.entries) {
    final o = out[e.key];
    out[e.key] = e.value is Map<String, dynamic> && o is Map<String, dynamic>
        ? combinePatches(o, e.value as Json)
        : e.value;
  }
  return out;
}

/// Where this device is; null (in tests) to say nothing.
final deviceZoneProvider = Provider<Future<String?> Function()>(
  (_) => timeZoneHere,
);

final uiPrefsProvider = NotifierProvider<UiPrefsController, UiPrefs>(
  UiPrefsController.new,
);

/// Keeps the per-user preferences document in step with the server.
///
/// Changes apply at once and are sent as merge patches, one at a time; ones
/// that could not be sent are kept (also across restarts) and retried when
/// the live connection comes back. A cached copy per user lets the app start
/// with the right look before the network answers.
class UiPrefsController extends Notifier<UiPrefs> {
  String? _user;
  Json _base = const {};
  int _baseRevision = 0;
  Json _pending = {};
  bool _sending = false;
  bool _loaded = false;

  String get _cacheKey => 'ui_prefs_cache:$_user';
  String get _pendingKey => 'ui_prefs_pending:$_user';

  @override
  UiPrefs build() {
    final session = ref.watch(
      sessionProvider.select(
        (s) => s.phase == SessionPhase.loggedIn ? s.user?.id : null,
      ),
    );
    _user = session;
    _base = const {};
    _baseRevision = 0;
    _pending = {};
    _sending = false;
    _loaded = false;
    _zone = null;
    if (session == null) return const UiPrefs();
    final sp = ref.read(sharedPreferencesProvider);
    try {
      final c = jsonDecode(sp.getString(_cacheKey) ?? '{}');
      if (c is Map<String, dynamic>) {
        _base = asJson(c['doc']);
        _baseRevision = c['revision'] is int ? c['revision'] as int : 0;
      }
      final p = jsonDecode(sp.getString(_pendingKey) ?? '{}');
      if (p is Map<String, dynamic>) _pending = p;
    } on FormatException {
      // A damaged cache is only a slower start.
    }
    Future.microtask(refresh);
    return _view();
  }

  UiPrefs _view() => UiPrefs(
    revision: _baseRevision,
    doc: asJson(mergePatch(_base, _pending)),
    loaded: _loaded,
  );

  /// Fetches the document (after sign-in, a reconnect or a change elsewhere)
  /// and sends anything still pending.
  Future<void> refresh() async {
    final user = _user;
    if (user == null) return;
    try {
      final p = await ref.read(apiProvider).prefs();
      if (!ref.mounted || user != _user) return;
      if (p.revision >= _baseRevision) _setBase(p.revision, p.doc);
      _loaded = true;
      state = _view();
      if (p.revision == 0) _adoptLocalSettings();
    } on ApiException {
      return; // Offline: keep the cached copy.
    }
    await _flush();
    await _tellZone(user);
  }

  /// What this client has told, or seen to be known already.
  String? _zone;

  /// The server needs the user's time zone to know when the days in a rule
  /// begin. Told once, and again when this device is somewhere else: two
  /// devices in different places would otherwise correct each other for ever.
  Future<void> _tellZone(String user) async {
    final here = await ref.read(deviceZoneProvider)();
    if (here == null ||
        !ref.mounted ||
        user != _user ||
        !_loaded ||
        here == _zone) {
      return;
    }
    _zone = here;
    if (state.at(['time_zone']) != here) await set(['time_zone'], here);
  }

  /// First sign-in with synced preferences: this device's settings from
  /// before they were synced become the account's.
  void _adoptLocalSettings() {
    final sp = ref.read(sharedPreferencesProvider);
    final theme = sp.getString('theme_settings');
    final undo = sp.getInt('undo_send_secs');
    final format = sp.getString('default_body_format');
    Object? appearance;
    try {
      appearance = theme == null ? null : jsonDecode(theme);
    } on FormatException {
      appearance = null;
    }
    if (appearance is Map<String, dynamic>) {
      appearance = {...appearance}..remove('updated_at');
    } else {
      appearance = null;
    }
    final patch = <String, dynamic>{
      'appearance': ?appearance,
      if (undo != null || format != null)
        'sending': {'undo_secs': ?undo, 'format': ?format},
    };
    _pending = combinePatches(patch, _pending);
  }

  /// A `prefs_changed` event: refetch unless this client already has it.
  void onRemoteRevision(int revision) {
    if (revision > _baseRevision) refresh();
  }

  /// Applies [patch] now and sends it to the server.
  Future<void> patch(Json patch) async {
    if (_user == null) return;
    _pending = combinePatches(_pending, patch);
    _savePending();
    state = _view();
    await _flush();
  }

  /// Sets one value at [path].
  Future<void> set(List<String> path, Object? value) {
    Object? p = value;
    for (final k in path.reversed) {
      p = <String, dynamic>{k: p};
    }
    return patch(p! as Json);
  }

  Future<void> _flush() async {
    final user = _user;
    if (_sending || _pending.isEmpty || user == null) return;
    _sending = true;
    final sent = _pending;
    _pending = {};
    var ok = false;
    try {
      final p = await ref.read(apiProvider).patchPrefs(sent);
      if (!ref.mounted || user != _user) return;
      _setBase(p.revision, p.doc);
      ok = true;
    } on ApiException catch (e) {
      final retry =
          e is NetworkException ||
          e is ServerException ||
          e is RateLimitedException ||
          e is UpstreamException;
      // Kept for the next reconnect, under anything changed since; a refused
      // one (too large, malformed) is dropped.
      if (retry && ref.mounted && user == _user) {
        _pending = combinePatches(sent, _pending);
      }
    } finally {
      _sending = false;
    }
    if (!ref.mounted || user != _user) return;
    _savePending();
    state = _view();
    // More changed while this one was on its way.
    if (ok && _pending.isNotEmpty) await _flush();
  }

  void _setBase(int revision, Json doc) {
    _base = doc;
    _baseRevision = revision;
    ref
        .read(sharedPreferencesProvider)
        .setString(_cacheKey, jsonEncode({'revision': revision, 'doc': doc}));
  }

  void _savePending() {
    final sp = ref.read(sharedPreferencesProvider);
    if (_pending.isEmpty) {
      sp.remove(_pendingKey);
    } else {
      sp.setString(_pendingKey, jsonEncode(_pending));
    }
  }
}
