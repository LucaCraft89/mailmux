import 'dart:async';
import 'dart:convert';
import 'dart:math';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/prefs/ui_prefs.dart';
import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/offline/offline_cache.dart';
import '../../core/desktop/desktop_app.dart';
import '../../core/load_failures.dart';
import '../../core/net/client.dart';
import '../../core/providers.dart';
import '../../core/push/device_push.dart';
import '../../core/push/mail_notices.dart';
import '../../core/push/push_messages.dart';
import '../../core/push/push_strings.dart';
import '../../core/sse/sse_client.dart';
import '../../core/toast/toast.dart';
import '../accounts/accounts_controller.dart';
import '../accounts/import_line.dart';
import '../compose/send_toasts.dart';
import '../auth/session_controller.dart';
import '../theme/theme_controller.dart' show sharedPreferencesProvider;

class LiveState {
  const LiveState({
    this.connected = false,
    this.unreachable = false,
    this.goingDown = false,
    this.revision = 0,
    this.disk = const DiskEvent(DiskLevel.ok, 0),
    this.clockAhead = 0,
    this.backup = const BackupEvent(),
    this.update = const UpdateEvent(null),
    this.apps,
  });

  final bool connected;

  /// Several reconnects in a row failed, or the heartbeat went silent.
  final bool unreachable;

  /// The server announced a planned stop.
  final bool goingDown;

  /// Bumped on every `changed` event (and on reconnect) so lists refetch.
  final int revision;

  /// Space on the server's disk.
  final DiskEvent disk;

  /// Seconds the server's clock is ahead; 0 when it is right.
  final int clockAhead;
  final BackupEvent backup;

  /// A newer version of the server.
  final UpdateEvent update;

  /// The newest apps, once the server has looked.
  final AppsEvent? apps;

  LiveState copyWith({
    bool? connected,
    bool? unreachable,
    bool? goingDown,
    int? revision,
    DiskEvent? disk,
    int? clockAhead,
    BackupEvent? backup,
    UpdateEvent? update,
    AppsEvent? apps,
  }) => LiveState(
    connected: connected ?? this.connected,
    unreachable: unreachable ?? this.unreachable,
    goingDown: goingDown ?? this.goingDown,
    revision: revision ?? this.revision,
    disk: disk ?? this.disk,
    clockAhead: clockAhead ?? this.clockAhead,
    backup: backup ?? this.backup,
    update: update ?? this.update,
    apps: apps ?? this.apps,
  );
}

final liveEventsProvider = NotifierProvider<LiveEventsController, LiveState>(
  LiveEventsController.new,
);

/// Keeps one `/events` SSE connection open while logged in.
///
/// Reconnects with exponential backoff (1 s .. 10 s, or 30 s out of sight, with
/// jitter), and at once when the app comes back into sight. After
/// [unreachableAfter] consecutive failures the UI shows "server unreachable"
/// (the heartbeat idea from PLAN.md: the client notices a missing server on
/// its own). On native platforms the server's keep-alive comments act as a
/// heartbeat and a silent connection is dropped after [heartbeatTimeout].
class LiveEventsController extends Notifier<LiveState> {
  static const unreachableAfter = 2;
  static const heartbeatTimeout = Duration(seconds: 45);

  /// Back in sight, a connection that was silent for longer is not trusted:
  /// the server shows life every 15 seconds.
  static const staleAfter = Duration(seconds: 20);

  @visibleForTesting
  static DateTime Function() now = DateTime.now;

  /// Changes in quick succession (an import, a clean-up of old mail) refetch
  /// at most this often; the first of them at once.
  static const refetchEvery = Duration(seconds: 2);

  StreamSubscription<SseFrame>? _sub;
  Timer? _retry;
  Timer? _watchdog;
  Timer? _refetch;
  Timer? _resend;
  bool _changedAgain = false;
  int _failures = 0;

  /// Counts the connections: a retry that was overtaken gives up.
  int _turn = 0;
  DateTime? _hiddenAt;
  DateTime _lastFrame = now();
  bool _sawHeartbeat = false;
  final _rand = Random();

  @override
  LiveState build() {
    final session = ref.watch(sessionProvider);
    ref.onDispose(_stop);
    final life = AppLifecycleListener(
      onHide: () => _hiddenAt = now(),
      onShow: _backInSight,
    );
    ref.onDispose(life.dispose);
    final OfflineCache(:pending, :letters) = ref.read(offlineCacheProvider);
    final waiting = Listenable.merge([pending, letters]);
    waiting.addListener(_waiting);
    ref.onDispose(() => waiting.removeListener(_waiting));
    if (session.phase == SessionPhase.loggedIn && session.token != null) {
      Future.microtask(_connect);
    }
    return const LiveState();
  }

  /// Phones cut the connections of apps in the background, often without a
  /// word, and hold back their timers.
  void _backInSight() {
    final hiddenAt = _hiddenAt;
    _hiddenAt = null;
    if (!ref.mounted || hiddenAt == null) return;
    if (now().difference(hiddenAt) >= const Duration(seconds: 10)) {
      final client = ref.read(httpClientProvider);
      if (client is RenewableClient) client.renew();
    }
    if (_sub == null) return; // not signed in
    final silent = _sawHeartbeat && now().difference(_lastFrame) >= staleAfter;
    if (state.connected && !silent) return;
    _failures = 0;
    state = state.copyWith(connected: false, unreachable: false);
    retryNow();
  }

  void _stop() {
    _turn++;
    _sub?.cancel();
    _sub = null;
    _retry?.cancel();
    _watchdog?.cancel();
    _refetch?.cancel();
    _refetch = null;
    _changedAgain = false;
    _resend?.cancel();
    _resend = null;
  }

  /// Something is waiting though the connection is up: one request got lost.
  void _waiting() {
    final OfflineCache(:pending, :letters) = ref.read(offlineCacheProvider);
    if (pending.isEmpty && letters.due.isEmpty) return;
    if (!state.connected || (_resend?.isActive ?? false)) return;
    _resend = Timer(const Duration(seconds: 10), _sendPending);
  }

  Future<void> _sendPending() async {
    if (!ref.mounted) return;
    final api = ref.read(apiProvider);
    final refused = await api.sendPending();
    final (sent, unsent) = await api.sendLetters();
    if (!ref.mounted) return;
    if (refused > 0) _changed(); // back to how they are
    final toasts = ref.read(toastsProvider.notifier);
    final l = toasts.l10n;
    if (l != null) {
      if (refused > 0) toasts.error(l.changesRefused(refused));
      if (unsent > 0) toasts.error(l.lettersNotSent(unsent));
      if (sent > 0) {
        toasts.show(l.lettersSending(sent), icon: Icons.send_outlined);
      }
    }
    _waiting(); // stopped half way
  }

  void _changed() {
    if (_refetch != null) {
      _changedAgain = true;
      return;
    }
    state = state.copyWith(revision: state.revision + 1);
    _refetch = Timer(refetchEvery, () {
      _refetch = null;
      if (!_changedAgain) return;
      _changedAgain = false;
      _changed();
    });
  }

  void _connect() {
    if (!ref.mounted) return;
    _turn++;
    _sub?.cancel();
    final api = ref.read(apiProvider);
    if (api.token == null) return;
    _sub = ref
        .read(sseClientProvider)
        .connect(api.eventsUri())
        .listen(
          _onFrame,
          onError: (Object _) => _onDrop(),
          onDone: _onDrop,
          cancelOnError: true,
        );
  }

  void _armWatchdog() {
    _watchdog?.cancel();
    // Browsers hide keep-alive comments, so only enforce once we have seen one.
    if (!_sawHeartbeat) return;
    _watchdog = Timer(heartbeatTimeout, () {
      _sub?.cancel();
      _onDrop();
    });
  }

  void _onFrame(SseFrame f) {
    if (!ref.mounted) return;
    _lastFrame = now();
    switch (f) {
      case SseOpen():
        final wasDown = !state.connected;
        _failures = 0;
        // Preferences changed elsewhere, or changes made here offline.
        if (wasDown) ref.read(uiPrefsProvider.notifier).refresh();
        // Something may have changed while we were away: refetch once.
        state = state.copyWith(
          connected: true,
          unreachable: false,
          goingDown: false,
          revision: wasDown ? state.revision + 1 : state.revision,
        );
        if (wasDown) loadFailures.retry(ref.container);
        if (!_noticesFrom) unawaited(_startNotices());
        unawaited(_sendPending());
        _armWatchdog();
      case SseHeartbeat():
        _sawHeartbeat = true;
        _armWatchdog();
      case SseMessage(:final data):
        _armWatchdog();
        _handle(data);
    }
  }

  void _handle(String data) {
    Object? j;
    try {
      j = jsonDecode(data);
    } on FormatException {
      return;
    }
    if (j is! Map<String, dynamic>) return;
    final ev = ServerEvent.fromJson(j);
    switch (ev) {
      case ChangedEvent():
        _changed();
      case AccountStatusEvent(:final accountId, :final status):
        ref.read(accountsProvider.notifier).applyStatus(accountId, status);
      case ImportProgressEvent(:final accountId, :final progress):
        ref.read(accountsProvider.notifier).applyProgress(accountId, progress);
        ref.read(importLeftProvider.notifier).saw(accountId, progress);
      case DiskEvent():
        state = state.copyWith(disk: ev);
      case BackupEvent():
        state = state.copyWith(backup: ev);
      case UpdateEvent():
        state = state.copyWith(update: ev);
      case AppsEvent():
        state = state.copyWith(apps: ev);
      case ClockEvent(:final aheadSecs):
        state = state.copyWith(clockAhead: aheadSecs);
      case ServerGoingDownEvent():
        state = state.copyWith(goingDown: true);
      case PrefsChangedEvent(:final revision):
        ref.read(uiPrefsProvider.notifier).onRemoteRevision(revision);
      case OutboxStatusEvent():
        ref.read(sendToastsProvider).onStatus(ev);
      case ChangesRefusedEvent(:final accountId, :final messages, :final error):
        final toasts = ref.read(toastsProvider.notifier);
        final l = toasts.l10n;
        if (l != null) {
          toasts.error(
            l.movesRefused(
              messages,
              ref.read(accountByIdProvider)[accountId]?.email ?? '',
              shortError(error),
            ),
          );
        }
      case NoticeEvent(:final payload):
        unawaited(_notice(payload));
      case null:
        break;
    }
  }

  /// From when on new mail gets notifications here.
  bool _noticesFrom = false;

  MailNotices _mailNotices(DesktopApp desktop) {
    final api = ref.read(apiProvider);
    return MailNotices(
      api,
      desktop.mail(api),
      ref.read(sharedPreferencesProvider),
      pictures: false,
      most: 3,
    );
  }

  /// What came while the app was closed is in the list, not news.
  Future<void> _startNotices() async {
    final desktop = ref.read(desktopAppProvider);
    if (desktop == null) return;
    try {
      await _mailNotices(desktop).skip();
      _noticesFrom = true;
    } catch (_) {
      // An older server, or it is away again: with the next connection.
    }
  }

  /// Whether new mail got notifications that say what it is.
  Future<bool> _newMail(DesktopApp desktop) async {
    final details =
        ref.read(sharedPreferencesProvider).getBool(noticeDetailsKey) ?? true;
    return _noticesFrom && details && await _mailNotices(desktop).onPush();
  }

  /// Only the desktop apps notify from here: elsewhere the push service does.
  Future<void> _notice(Object? payload) async {
    final desktop = ref.read(desktopAppProvider);
    final notice = noticeForPayload(payload, devicePushStrings());
    if (desktop == null || notice == null) return;
    // New mail shows by itself in a window that is in use.
    final inUse =
        WidgetsBinding.instance.lifecycleState == AppLifecycleState.resumed;
    final newMail = notice.tag == PushNotice.newMailTag;
    try {
      final enabled = await ref.read(devicePushProvider).isEnabled();
      if (newMail && (inUse || !enabled)) return await _startNotices();
      if (!enabled || (newMail && await _newMail(desktop))) return;
      await desktop.notify(notice);
    } catch (e) {
      debugPrint('notification failed: $e');
    }
  }

  void _onDrop() {
    if (!ref.mounted) return;
    _watchdog?.cancel();
    _failures++;
    state = state.copyWith(
      connected: false,
      unreachable: _failures > unreachableAfter,
    );
    final longest = _hiddenAt == null ? 10 : 30;
    final base = min(longest, pow(2, min(_failures - 1, 5)).toInt());
    final delay = Duration(milliseconds: base * 1000 + _rand.nextInt(500));
    _retry?.cancel();
    final turn = _turn;
    _retry = Timer(delay, () async {
      // A 401 means the session was revoked: log out instead of looping.
      final api = ref.read(apiProvider);
      final ready = await api.ready();
      if (!ref.mounted || turn != _turn) return;
      if (!ready) return _onDrop();
      try {
        await api.me();
      } on UnauthorizedException {
        await ref.read(sessionProvider.notifier).expire();
        return;
      } on ApiException {
        // Transient: try the stream anyway.
      }
      if (ref.mounted && turn == _turn) _connect();
    });
  }

  /// Manual "retry now" from the banner.
  void retryNow() {
    _retry?.cancel();
    _watchdog?.cancel();
    _connect();
  }
}
