import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/api/api_client.dart';
import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/offline/offline_cache.dart';
import '../auth/session_controller.dart';
import '../live/live_events.dart';
import 'inbox_tabs.dart';

final offlineDownloadProvider = Provider<OfflineDownload>((ref) {
  final d = OfflineDownload(ref.watch(apiProvider), () {
    return ref.read(inboxTabsProvider) ? inboxCategories : const [];
  });
  ref.onDispose(d.dispose);
  if (ref.watch(offlineMailProvider) &&
      ref.watch(offlineCacheProvider).active) {
    ref.listen(
      liveEventsProvider.select((s) => s.connected ? s.revision : null),
      (_, revision) {
        if (revision != null) d.soon();
      },
      fireImmediately: true,
    );
  }
  return d;
});

/// Fetches the newest conversations of the inbox in the background, so that
/// they can be read without the server even if never opened. The API client
/// keeps the answers.
class OfflineDownload {
  OfflineDownload(this._api, this._tabs);

  final MailmuxApi _api;
  final List<String> Function() _tabs;

  static const conversations = 50;

  /// Newest messages of a long conversation.
  static const messages = 10;
  static const settle = Duration(seconds: 5);
  static const every = Duration(minutes: 2);
  static const _doneKey = 'downloaded';

  Timer? _timer;
  bool _running = false;
  bool _again = false;
  bool _disposed = false;
  DateTime? _last;

  void dispose() {
    _disposed = true;
    _timer?.cancel();
  }

  /// Runs once things are quiet, and not more often than [every].
  void soon() {
    if (_running) {
      _again = true;
      return;
    }
    if (_timer?.isActive ?? false) return;
    final since = _last == null ? every : DateTime.now().difference(_last!);
    final wait = every - since;
    _timer = Timer(wait > settle ? wait : settle, run);
  }

  @visibleForTesting
  Future<void> run() async {
    _running = true;
    try {
      await _run();
    } on ApiException {
      // The next change tries again.
    } finally {
      _running = false;
      _last = DateTime.now();
      if (_again && !_disposed) {
        _again = false;
        soon();
      }
    }
  }

  Future<void> _run() async {
    final cache = _api.offline;
    if (cache == null || !cache.active) return;
    final epoch = cache.epoch;
    final saved = await cache.read(_doneKey);
    final before = saved == null
        ? const <String, dynamic>{}
        : jsonDecode(utf8.decode(saved)) as Map<String, dynamic>;

    // Needed to start without the server; a login does not fetch it.
    if (await cache.read('/auth/me') == null) await _api.me();
    final inbox = await _api.threads(role: 'inbox', limit: conversations);
    for (final tab in _tabs()) {
      if (_disposed) return;
      await _api.threads(role: 'inbox', category: tab);
    }
    final done = <String, String>{};
    try {
      for (final t in inbox) {
        if (_disposed || cache.serverDown || epoch != cache.epoch) return;
        final version = _version(t);
        try {
          if (before[t.id] != version) {
            final rows = await _api.thread(t.id);
            for (final m in rows.reversed.take(messages)) {
              final key = OfflineCache.keyFor(
                '/messages/${Uri.encodeComponent(m.id)}',
                null,
              )!;
              if (_disposed) return;
              if (await cache.read(key) == null) await _api.message(m.id);
            }
          }
        } on NetworkException {
          return;
        } on ApiException {
          continue; // Next time; the others can still be fetched.
        }
        done[t.id] = version;
      }
    } finally {
      await cache.write(_doneKey, utf8.encode(jsonEncode(done)), epoch);
    }
  }

  static String _version(ThreadSummary t) =>
      '${t.lastDateRaw} ${t.messageCount} ${t.unreadCount} ${t.flagged}';
}
