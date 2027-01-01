import 'dart:async';
import 'dart:convert';
import 'dart:math';

import 'package:crypto/crypto.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/activity.dart';
import '../../core/api/api_client.dart';
import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/browser_login/browser_login.dart';
import '../../core/offline/offline_cache.dart';
import '../../core/passkeys/passkeys.dart';
import '../../core/platform/platform_info.dart';
import '../../core/providers.dart';
import '../../core/sso/sso.dart';
import '../theme/theme_controller.dart' show sharedPreferencesProvider;

/// The server is older than signing in through the browser.
class BrowserLoginTooOld implements Exception {
  const BrowserLoginTooOld();
}

enum SessionPhase {
  loading,
  needsServer,
  unreachable,
  needsSetup,
  loggedOut,
  loggedIn,
}

class SessionState {
  const SessionState({
    required this.phase,
    this.server,
    this.token,
    this.user,
    this.problem,
  });
  final SessionPhase phase;
  final Uri? server;
  final String? token;
  final Me? user;

  /// Why it is [SessionPhase.unreachable], in the words of the system.
  final String? problem;

  SessionState copyWith({
    SessionPhase? phase,
    Uri? server,
    String? token,
    Me? user,
    bool clearToken = false,
  }) => SessionState(
    phase: phase ?? this.phase,
    server: server ?? this.server,
    token: clearToken ? null : (token ?? this.token),
    user: clearToken ? null : (user ?? this.user),
  );
}

final sessionProvider = NotifierProvider<SessionController, SessionState>(
  SessionController.new,
);

/// API client bound to the current server and token. Rebuilt on login/logout.
final apiProvider = Provider<MailmuxApi>((ref) {
  final s = ref.watch(sessionProvider);
  return MailmuxApi(
    server: s.server ?? Uri.parse('http://localhost'),
    token: s.token,
    client: ref.watch(httpClientProvider),
    offline: ref.watch(offlineCacheProvider),
  );
});

final currentUserProvider = Provider<Me?>(
  (ref) => ref.watch(sessionProvider).user,
);

class SessionController extends Notifier<SessionState> {
  static const _kServer = 'server_url';
  static const _kToken = 'session_token';

  static const kRecentSearches = 'search_recent';

  /// A sign-in in the browser: Android may end the app meanwhile.
  static const _kBrowser = 'browser_login';

  /// Wait for the server at start when there is saved mail to show.
  static const _patience = Duration(seconds: 5);

  @override
  SessionState build() {
    Future.microtask(() => _starting(_restore));
    return const SessionState(phase: SessionPhase.loading);
  }

  bool _retrying = false;

  OfflineCache get _offline => ref.read(offlineCacheProvider);

  MailmuxApi _api(Uri server, [String? token]) => MailmuxApi(
    server: server,
    token: token,
    client: ref.read(httpClientProvider),
    offline: _offline,
  );

  /// Whatever goes wrong at the start is said, instead of loading for ever.
  Future<void> _starting(Future<void> Function() work) async {
    try {
      await work();
    } catch (e) {
      if (!ref.mounted || !_undecided) return;
      state = SessionState(
        phase: SessionPhase.unreachable,
        server: state.server,
        problem: e is TimeoutException ? 'timeout' : '$e',
      );
    }
  }

  /// Still finding out who is signed in where. Afterwards an answer that
  /// comes late must not change it.
  bool get _undecided =>
      state.phase == SessionPhase.loading ||
      state.phase == SessionPhase.unreachable;

  /// What is kept on this device for [key]. The system's safe may not answer.
  Future<String?> _kept(String key) async {
    final doing = beginStep(DoingStep.signIn);
    try {
      return await ref
          .read(credentialStoreProvider)
          .read(key)
          .timeout(const Duration(minutes: 1)); // may ask for a password
    } finally {
      doing.done();
    }
  }

  Future<Me?> _savedMe(MailmuxApi api) async {
    final doing = beginStep(DoingStep.savedMail);
    try {
      return await api.savedMe().timeout(_patience);
    } catch (_) {
      // Only for when the server is away.
      return null;
    } finally {
      doing.done();
    }
  }

  Future<void> _restore() async {
    final saved = await _kept(_kServer);
    final raw = saved ?? defaultServerUrl();
    if (raw == null) {
      state = const SessionState(phase: SessionPhase.needsServer);
      return;
    }
    final Uri server;
    try {
      server = normaliseServerUrl(raw);
    } on FormatException {
      state = const SessionState(phase: SessionPhase.needsServer);
      return;
    }
    state = SessionState(phase: SessionPhase.loading, server: server);
    await _probe(server, await _kept(_kToken));
    final back = ref.read(ssoBrowserProvider).takeReturn();
    if (back != null) await _finishSso(server, back);
    await _resumeBrowserLogin(server);
  }

  Future<void> _resumeBrowserLogin(Uri server) async {
    if (state.phase != SessionPhase.loggedOut) return;
    final back = await ref.read(browserLoginProvider).takeReturn();
    if (back == null) return;
    final store = ref.read(credentialStoreProvider);
    final kept = (await store.read(_kBrowser))?.split(' ');
    await store.delete(_kBrowser);
    if (kept?.length != 2 || kept![0] != back.state) return;
    try {
      await _loggedIn(
        server,
        await _api(server)
            .finishBrowserLogin(code: back.code, verifier: kept[1]),
      );
    } on ApiException {
      // The login screen is there to try again.
    }
  }

  /// Signs in on the server's page in the browser. False when called off.
  /// Throws [BrowserNotOpened], and [BrowserLoginTooOld] when the server does
  /// not know this.
  Future<bool> loginWithBrowser(DonePage done) async {
    final server = state.server!;
    final api = _api(server);
    if (!await api.browserLoginAvailable()) throw const BrowserLoginTooOld();
    final (key, verifier) = (_random(), _random());
    final store = ref.read(credentialStoreProvider);
    await store.write(_kBrowser, '$key $verifier');
    try {
      final code = await ref
          .read(browserLoginProvider)
          .ask(
            (to) => server.replace(
              path: server.path.isEmpty ? '/' : server.path,
              fragment:
                  'app?${Uri(
                    queryParameters: AppRequest(challenge: _challenge(verifier), state: key, to: to, device: deviceName()).toQuery(),
                  ).query}',
            ),
            state: key,
            done: done,
          );
      if (code == null) return false;
      await _loggedIn(
        server,
        await api.finishBrowserLogin(code: code, verifier: verifier),
      );
      return true;
    } finally {
      await store.delete(_kBrowser);
    }
  }

  static String _random() {
    final r = Random.secure();
    return _base64([for (var i = 0; i < 32; i++) r.nextInt(256)]);
  }

  static String _challenge(String verifier) =>
      _base64(sha256.convert(ascii.encode(verifier)).bytes);

  static String _base64(List<int> b) => base64Url.encode(b).replaceAll('=', '');

  /// Leaves for the identity provider; the app starts anew on return.
  Future<void> loginWithSso() async {
    final start = await _api(state.server!).beginSsoLogin();
    ref.read(ssoBrowserProvider).leave(start, link: false);
  }

  Future<void> _finishSso(Uri server, SsoReturn back) async {
    final loggedIn = state.phase == SessionPhase.loggedIn;
    final outcome = ref.read(ssoOutcomeProvider.notifier);
    try {
      if (back.link) {
        if (!loggedIn) return;
        await _api(
          server,
          state.token,
        ).finishSsoLink(state: back.state, code: back.code, key: back.key);
        outcome.set(SsoOutcome.linked);
      } else if (state.phase == SessionPhase.loggedOut) {
        await _loggedIn(
          server,
          await _api(server).finishSsoLogin(
            state: back.state,
            code: back.code,
            key: back.key,
            deviceName: deviceName(),
          ),
        );
      }
    } on ApiException catch (e) {
      outcome.set(switch (e) {
        BadRequestException(message: 'sso_unlinked') => SsoOutcome.unlinked,
        ConflictException() => SsoOutcome.taken,
        _ => SsoOutcome.failed,
      });
    }
  }

  /// Retry after "server unreachable" on the start screen; [quietly] without
  /// leaving that screen before there is an answer.
  Future<void> retry({bool quietly = false}) async {
    final s = state.server;
    if (!quietly) {
      state = SessionState(phase: SessionPhase.loading, server: s);
    }
    if (_retrying) return;
    _retrying = true;
    await _starting(
      s == null ? _restore : () async => _probe(s, await _kept(_kToken)),
    );
    _retrying = false;
  }

  Future<void> _probe(Uri server, String? token) async {
    final api = _api(server, token);
    final saved = token == null ? null : await _savedMe(api);
    Future<T> soon<T>(Future<T> asked) => saved == null
        ? asked
        : asked.timeout(
            _patience,
            onTimeout: () => throw const NetworkException('timeout'),
          );
    try {
      final needsSetup = await soon(api.needsSetup());
      if (!_undecided) return;
      if (needsSetup) {
        state = SessionState(phase: SessionPhase.needsSetup, server: server);
        return;
      }
      if (token != null) {
        try {
          final me = await soon(api.me());
          if (!_undecided) return;
          _offline.letters.user = me.id;
          state = SessionState(
            phase: SessionPhase.loggedIn,
            server: server,
            token: token,
            user: me,
          );
          return;
        } on UnauthorizedException {
          await ref.read(credentialStoreProvider).delete(_kToken);
          await _offline.forget();
          if (!_undecided) return;
        }
      }
      state = SessionState(phase: SessionPhase.loggedOut, server: server);
    } on ApiException catch (e) {
      if (!_undecided) return;
      if (saved != null) {
        // Read what is on this device; the live connection keeps trying and
        // logs out if the session has ended meanwhile.
        _offline.serverDown = true;
        _offline.letters.user = saved.id;
        state = SessionState(
          phase: SessionPhase.loggedIn,
          server: server,
          token: token,
          user: saved,
        );
        return;
      }
      state = SessionState(
        phase: SessionPhase.unreachable,
        server: server,
        token: token,
        problem: e.message,
      );
    }
  }

  /// Validates and stores a server URL typed by the user. Throws
  /// [FormatException] or [ApiException].
  Future<void> setServer(String input) async {
    final server = normaliseServerUrl(input);
    final needs = await _api(server).needsSetup();
    await ref.read(credentialStoreProvider).write(_kServer, server.toString());
    // Stay on the current screen (it goes on to log in) unless setup is needed.
    state = needs
        ? SessionState(phase: SessionPhase.needsSetup, server: server)
        : state.copyWith(server: server);
  }

  /// Back to the server picker (native apps, or web pointing elsewhere).
  Future<void> changeServer() async {
    await ref.read(credentialStoreProvider).delete(_kToken);
    _offline.letters.clear();
    await _offline.forget();
    state = SessionState(phase: SessionPhase.needsServer, server: state.server);
  }

  /// Throws [TotpRequiredException] when a second factor is needed.
  Future<void> login({
    required String email,
    required String password,
    String? totp,
  }) async {
    final server = state.server!;
    final res = await _api(server).login(
      email: email.trim(),
      password: password,
      totp: totp,
      deviceName: deviceName(),
    );
    await _loggedIn(server, res);
  }

  /// Logs in with a passkey. Throws [PasskeyCancelled] when the user, or
  /// the device, called it off.
  Future<void> loginWithPasskey() async {
    final server = state.server!;
    final api = _api(server);
    final c = await api.beginPasskeyLogin();
    final credential = await ref.read(passkeysProvider).get(c.options);
    await _loggedIn(
      server,
      await api.finishPasskeyLogin(
        id: c.id,
        credential: credential,
        deviceName: deviceName(),
      ),
    );
  }

  Future<void> _loggedIn(Uri server, LoginResult res) async {
    final store = ref.read(credentialStoreProvider);
    await store.write(_kServer, server.toString());
    await store.write(_kToken, res.token);
    _offline.letters.user = res.user.id;
    state = SessionState(
      phase: SessionPhase.loggedIn,
      server: server,
      token: res.token,
      user: res.user,
    );
  }

  Future<void> setupAdmin({
    required String email,
    required String password,
    required String displayName,
  }) async {
    await _api(state.server!).setup(
      email: email.trim(),
      password: password,
      displayName: displayName.trim(),
    );
    await login(email: email, password: password);
  }

  Future<void> refreshMe() async {
    // Not apiProvider: it watches this notifier, so reading it here is a cycle.
    final me = await _api(state.server!, state.token).me();
    state = state.copyWith(user: me);
  }

  Future<void> logout() async {
    // Stop this device's notifications for the account being signed out of.
    try {
      final push = ref.read(devicePushProvider);
      if (push.isSupported && await push.isEnabled()) {
        await push
            .disable(_api(state.server!, state.token))
            .timeout(const Duration(seconds: 5));
      }
    } catch (_) {
      // Best effort: the server drops subscriptions that stop working.
    }
    try {
      await _api(state.server!, state.token).logout();
    } on ApiException {
      // Already invalid or offline: forget the token locally anyway.
    }
    _offline.letters.clear();
    await expire();
  }

  /// Called when any request answers 401: the session was revoked or expired.
  Future<void> expire() async {
    await ref.read(credentialStoreProvider).delete(_kToken);
    await _offline.forget();
    await ref.read(sharedPreferencesProvider).remove(kRecentSearches);
    state = SessionState(phase: SessionPhase.loggedOut, server: state.server);
  }
}
