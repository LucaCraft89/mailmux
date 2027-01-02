import 'dart:async';
import 'dart:convert';
import 'dart:math';
import 'dart:typed_data';

import 'package:http/http.dart' as http;

import '../activity.dart';
import '../offline/letters.dart';
import '../offline/offline_cache.dart';
import '../time_zone/time_zone.dart';
import 'api_error.dart';
import 'http_date.dart';
import 'json.dart';
import 'models.dart';

/// Normalises what the user typed into a server origin, e.g.
/// `mail.example.com/` -> `https://mail.example.com`.
Uri normaliseServerUrl(String input) {
  var s = input.trim();
  if (s.isEmpty) throw const FormatException('empty');
  if (!s.contains('://')) s = 'https://$s';
  final u = Uri.parse(s);
  if (u.host.isEmpty || (u.scheme != 'http' && u.scheme != 'https')) {
    throw const FormatException('invalid');
  }
  var path = u.path;
  while (path.endsWith('/')) {
    path = path.substring(0, path.length - 1);
  }
  return u.replace(path: path, query: null, fragment: null);
}

/// Typed client for the Mailmux HTTP API (docs/dev/api.md).
///
/// The token is only ever placed in the Authorization header (or the SSE
/// query string, see [eventsUri]) and never logged.
class MailmuxApi {
  MailmuxApi({
    required this.server,
    this.token,
    http.Client? client,
    this.timeout = const Duration(seconds: 30),
    this.offline,
  }) : _client = client ?? http.Client();

  /// Server origin (scheme, host, port, optional path prefix).
  final Uri server;
  final String? token;
  final Duration timeout;
  final http.Client _client;

  /// Answers to fall back on when the server is away.
  final OfflineCache? offline;

  /// How long to wait for a server that did not answer last time, when there
  /// is a saved answer to show instead.
  static const _awayTimeout = Duration(seconds: 4);

  /// Below nginx's usual limit of 1 MB for a request.
  static const _pieceBytes = 960 * 1000;

  MailmuxApi withToken(String? token) => MailmuxApi(
    server: server,
    token: token,
    client: _client,
    timeout: timeout,
    offline: offline,
  );

  Uri uri(String path, [Map<String, String?>? query]) {
    final q = <String, String>{
      for (final e in (query ?? const <String, String?>{}).entries)
        if (e.value != null) e.key: e.value!,
    };
    return server.replace(
      path: '${server.path}/api/v1$path',
      queryParameters: q.isEmpty ? null : q,
    );
  }

  /// SSE URL; EventSource cannot set headers so the token goes in the query.
  Uri eventsUri() => uri('/events', {'access_token': token});

  Map<String, String> get authHeaders => {
    if (token != null) 'Authorization': 'Bearer $token',
  };

  Future<http.Response> _send(
    String method,
    String path, {
    Map<String, String?>? query,
    Object? body,
    Uint8List? bytes,
    String? contentType,
  }) async {
    final cache = offline;
    final key = method == 'GET' && cache != null && cache.active
        ? OfflineCache.keyFor(path, query)
        : null;
    if (key == null) {
      return _sendNow(
        method,
        path,
        query: query,
        body: body,
        bytes: bytes,
        contentType: contentType,
      );
    }
    final epoch = cache!.epoch;
    final saved = cache.serverDown ? await cache.read(key) : null;
    try {
      final res = await _sendNow(
        method,
        path,
        query: query,
        within: saved == null ? null : _awayTimeout,
      );
      // Opened for the reader only, such as encrypted mail.
      if (res.headers['cache-control'] != 'no-store') {
        unawaited(cache.write(key, res.bodyBytes, epoch));
      }
      if (path == '/threads' && epoch == cache.epoch) {
        final now = parseHttpDate(res.headers['date']);
        if (now != null) cache.setAsOf(now.toIso8601String());
      }
      return res;
    } on ApiException catch (e) {
      if (e is! NetworkException) rethrow;
      final kept = saved ?? await cache.read(key);
      if (kept == null || epoch != cache.epoch) rethrow;
      return http.Response.bytes(kept, 200);
    }
  }

  Future<http.Response> _sendNow(
    String method,
    String path, {
    Map<String, String?>? query,
    Object? body,
    Uint8List? bytes,
    String? contentType,
    Duration? within,
  }) async {
    final sent = body == null ? bytes : utf8.encode(jsonEncode(body));
    final parts = sent == null || sent.length <= _pieceBytes
        ? null
        : await _sendPieces(sent);
    final req = http.Request(method, uri(path, query));
    req.headers.addAll(authHeaders);
    req.headers['Accept'] = 'application/json';
    if (sent != null) {
      req.headers['Content-Type'] = body != null
          ? 'application/json'
          : contentType ?? 'application/octet-stream';
      if (parts == null) {
        req.bodyBytes = sent;
      } else {
        req.headers['X-Body-Parts'] = parts.join(',');
      }
    }
    http.Response res;
    final doing = beginRequest(server.host, method, path);
    try {
      final r = await _client.send(req).timeout(within ?? timeout);
      res = http.Response.bytes(
        await _body(r, doing),
        r.statusCode,
        request: r.request,
        headers: r.headers,
        isRedirect: r.isRedirect,
        persistentConnection: r.persistentConnection,
        reasonPhrase: r.reasonPhrase,
      );
    } on TimeoutException {
      offline?.serverDown = true;
      throw const NetworkException('timeout');
    } on http.ClientException catch (e) {
      offline?.serverDown = true;
      throw NetworkException(e.message);
    } on ApiException {
      rethrow;
    } catch (e) {
      // SocketException / HandshakeException on native; generic on web.
      offline?.serverDown = true;
      throw NetworkException(e.runtimeType.toString());
    } finally {
      doing.done();
    }
    // A reverse proxy's word that the server is not there; the server's own
    // errors are JSON.
    final away =
        const {502, 503, 504}.contains(res.statusCode) &&
        !(res.headers['content-type'] ?? '').contains('json');
    offline?.serverDown = away;
    if (away) throw NetworkException('gateway ${res.statusCode}');
    if (res.statusCode < 200 || res.statusCode >= 300) {
      var msg = '';
      try {
        final j = jsonDecode(utf8.decode(res.bodyBytes));
        if (j is Map<String, dynamic>) msg = jString(j, 'error');
      } catch (_) {
        msg = res.reasonPhrase ?? '';
      }
      throw ApiException.fromResponse(res.statusCode, msg);
    }
    return res;
  }

  /// Reads an answer to the end. It can stop in the middle, too: then this
  /// throws after [timeout] without a sign of life.
  Future<Uint8List> _body(http.StreamedResponse r, Doing doing) {
    final all = Completer<Uint8List>();
    final bytes = BytesBuilder(copy: false);
    late final StreamSubscription<List<int>> sub;
    late Timer silent;
    void arm() => silent = Timer(timeout, () {
      unawaited(sub.cancel());
      all.completeError(TimeoutException('answer', timeout));
    });
    doing.received = 0;
    arm();
    sub = r.stream.listen(
      (b) {
        bytes.add(b);
        doing.received = bytes.length;
        silent.cancel();
        arm();
      },
      onError: (Object e, StackTrace s) {
        silent.cancel();
        all.completeError(e, s);
      },
      onDone: () {
        silent.cancel();
        all.complete(bytes.takeBytes());
      },
      cancelOnError: true,
    );
    return all.future;
  }

  /// Uploads a large request in pieces, for the server to put together. A
  /// piece that does not get through is tried again, not the whole.
  Future<List<String>> _sendPieces(Uint8List all) async {
    final ids = <String>[];
    final tries = offline?.serverDown ?? false ? 1 : 4;
    for (var i = 0; i < all.length; i += _pieceBytes) {
      final piece = Uint8List.sublistView(
        all,
        i,
        min(i + _pieceBytes, all.length),
      );
      for (var again = 0; ; again++) {
        try {
          final res = await _sendNow(
            'POST',
            '/uploads',
            query: {'filename': 'part'},
            bytes: piece,
          );
          ids.add(jString(asJson(_decode(res)), 'id'));
          break;
        } on NetworkException {
          if (again + 1 >= tries) rethrow;
          await Future<void>.delayed(Duration(seconds: 1 << again));
        }
      }
    }
    return ids;
  }

  Future<Object?> _json(
    String method,
    String path, {
    Map<String, String?>? query,
    Object? body,
  }) async {
    final res = await _send(method, path, query: query, body: body);
    final j = _decode(res);
    final pending = offline?.pending;
    return method == 'GET' && pending != null
        ? pending.overlay(path, query, j)
        : j;
  }

  static Object? _decode(http.Response res) {
    if (res.bodyBytes.isEmpty) return null;
    try {
      return jsonDecode(utf8.decode(res.bodyBytes));
    } on FormatException {
      throw ServerException(res.statusCode, 'invalid JSON');
    }
  }

  /// A change to conversations. If the server is away it is kept to be sent
  /// later ([sendPending]) and the answer is `{"queued": true}`. [thread] and
  /// [stays] as in [PendingActions.add].
  Future<Json> _change(
    String path,
    Json body, {
    String? thread,
    bool stays = false,
  }) async {
    final cache = offline;
    if (cache == null || !cache.active) return _obj('POST', path, body: body);
    // In the order they were made.
    if (cache.pending.isEmpty) {
      final epoch = cache.epoch;
      try {
        return asJson(
          _decode(
            await _sendNow(
              'POST',
              path,
              body: body,
              within: cache.serverDown ? _awayTimeout : null,
            ),
          ),
        );
      } on NetworkException {
        if (epoch != cache.epoch) rethrow; // signed out meanwhile
      }
    }
    final asOf = thread == null ? await cache.asOf() : null;
    cache.pending.add(
      path,
      {...body, 'as_of': ?asOf},
      thread: thread,
      stays: stays,
    );
    return const {'queued': true};
  }

  /// Sends what waited for the server, in order. Returns how many changes it
  /// refused.
  Future<int> sendPending() async {
    final pending = offline?.pending;
    if (pending == null || pending.sending) return 0;
    pending.sending = true;
    var refused = 0;
    try {
      while (pending.first != null) {
        final item = pending.first!;
        try {
          await _sendNow(
            'POST',
            jString(item, 'path'),
            body: asJson(item['body']),
          );
        } on NetworkException {
          return refused;
        } on UnauthorizedException {
          return refused;
        } on RateLimitedException {
          return refused;
        } on NotFoundException {
          // The mail is gone.
        } on ApiException {
          refused++;
        }
        pending.remove(item);
      }
    } finally {
      pending.sending = false;
    }
    return refused;
  }

  Future<Json> _obj(
    String method,
    String path, {
    Map<String, String?>? query,
    Object? body,
  }) async {
    final j = await _json(method, path, query: query, body: body);
    if (j is Map<String, dynamic>) return j;
    throw const ServerException(200, 'unexpected response');
  }

  Future<List<Json>> _list(String path, {Map<String, String?>? query}) async =>
      asJsonList(await _json('GET', path, query: query));

  // ---- Setup and auth ----

  Future<bool> needsSetup() async =>
      jBool(await _obj('GET', '/setup'), 'needs_setup');

  /// Whether apps can sign in through the browser (servers from 0.1.0-beta.2).
  Future<bool> browserLoginAvailable() async =>
      (await _obj('GET', '/setup'))['app_login'] == true;

  /// In the browser: a code that lets an app in as this user.
  Future<String> allowApp({
    required String challenge,
    required String deviceName,
  }) async => jString(
    await _obj(
      'POST',
      '/auth/app',
      body: {'challenge': challenge, 'device_name': deviceName},
    ),
    'code',
  );

  Future<LoginResult> finishBrowserLogin({
    required String code,
    required String verifier,
  }) async => LoginResult.fromJson(
    await _obj(
      'POST',
      '/auth/app/finish',
      body: {'code': code, 'verifier': verifier},
    ),
  );

  /// Whether the server can take passkeys.
  Future<bool> passkeysAvailable() async =>
      jBool(await _obj('GET', '/setup'), 'passkeys');

  Future<PasskeyChallenge> beginPasskeyLogin() async =>
      PasskeyChallenge.fromJson(await _obj('POST', '/auth/passkeys/login'));

  Future<LoginResult> finishPasskeyLogin({
    required String id,
    required Json credential,
    required String deviceName,
  }) async => LoginResult.fromJson(
    await _obj(
      'POST',
      '/auth/passkeys/login/confirm',
      body: {'id': id, 'credential': credential, 'device_name': deviceName},
    ),
  );

  Future<List<PasskeyInfo>> passkeys() async =>
      (await _list('/auth/passkeys')).map(PasskeyInfo.fromJson).toList();

  Future<PasskeyChallenge> beginPasskey({
    required String password,
    String code = '',
  }) async => PasskeyChallenge.fromJson(
    await _obj(
      'POST',
      '/auth/passkeys',
      body: {'password': password, 'code': code},
    ),
  );

  Future<void> confirmPasskey({
    required String id,
    required String name,
    required Json credential,
  }) => _obj(
    'POST',
    '/auth/passkeys/confirm',
    body: {'id': id, 'name': name, 'credential': credential},
  );

  Future<void> removePasskey(String id) =>
      _json('DELETE', '/auth/passkeys/${Uri.encodeComponent(id)}');

  Future<String?> ssoName() async =>
      jStringOrNull(await _obj('GET', '/setup'), 'sso');

  Future<SsoStatus> sso() async =>
      SsoStatus.fromJson(await _obj('GET', '/auth/sso'));

  Future<SsoStart> beginSsoLogin() async =>
      SsoStart.fromJson(await _obj('POST', '/auth/sso/login'));

  Future<LoginResult> finishSsoLogin({
    required String state,
    required String code,
    required String key,
    required String deviceName,
  }) async => LoginResult.fromJson(
    await _obj(
      'POST',
      '/auth/sso/login/finish',
      body: {
        'state': state,
        'code': code,
        'key': key,
        'device_name': deviceName,
      },
    ),
  );

  Future<SsoStart> beginSsoLink({
    required String password,
    String code = '',
  }) async => SsoStart.fromJson(
    await _obj(
      'POST',
      '/auth/sso/link',
      body: {'password': password, 'code': code},
    ),
  );

  Future<void> finishSsoLink({
    required String state,
    required String code,
    required String key,
  }) => _obj(
    'POST',
    '/auth/sso/link/finish',
    body: {'state': state, 'code': code, 'key': key},
  );

  Future<void> removeSsoLink() => _json('DELETE', '/auth/sso/link');

  Future<Me> setup({
    required String email,
    required String password,
    required String displayName,
  }) async => Me.fromJson(
    await _obj(
      'POST',
      '/setup',
      body: {'email': email, 'password': password, 'display_name': displayName},
    ),
  );

  Future<LoginResult> login({
    required String email,
    required String password,
    String? totp,
    required String deviceName,
  }) async => LoginResult.fromJson(
    await _obj(
      'POST',
      '/auth/login',
      body: {
        'email': email,
        'password': password,
        if (totp != null && totp.isNotEmpty) 'totp': totp,
        'device_name': deviceName,
      },
    ),
  );

  Future<void> logout() => _json('POST', '/auth/logout');

  /// The user as last seen, when the server is away; null if not saved.
  Future<Me?> savedMe() async {
    final kept = await offline?.read('/auth/me');
    return kept == null
        ? null
        : Me.fromJson(jsonDecode(utf8.decode(kept)) as Json);
  }

  Future<Me> me() async => Me.fromJson(await _obj('GET', '/auth/me'));

  Future<List<SessionInfo>> sessions() async =>
      (await _list('/auth/sessions')).map(SessionInfo.fromJson).toList();

  /// Signs out every device but this one.
  Future<void> revokeOtherSessions() => _json('DELETE', '/auth/sessions');

  Future<void> revokeSession(String id) =>
      _json('DELETE', '/auth/sessions/${Uri.encodeComponent(id)}');

  Future<TotpEnrollment> beginTotp() async =>
      TotpEnrollment.fromJson(await _obj('POST', '/auth/totp'));

  /// Turns two-factor login on; returns the recovery codes (shown once).
  Future<List<String>> confirmTotp({
    required String secret,
    required String code,
    required String password,
  }) async => _codes(
    await _obj(
      'POST',
      '/auth/totp/confirm',
      body: {'secret': secret, 'code': code, 'password': password},
    ),
  );

  /// `code` is an authenticator code or an unused recovery code.
  Future<void> disableTotp({required String password, required String code}) =>
      _json(
        'POST',
        '/auth/totp/disable',
        body: {'password': password, 'code': code},
      );

  Future<List<String>> regenerateRecoveryCodes({
    required String password,
    required String code,
  }) async => _codes(
    await _obj(
      'POST',
      '/auth/totp/recovery-codes',
      body: {'password': password, 'code': code},
    ),
  );

  static List<String> _codes(Json j) =>
      (j['recovery_codes'] as List? ?? const []).cast<String>();

  /// `code` is needed when two-factor login is on.
  Future<void> changePassword({
    required String currentPassword,
    required String newPassword,
    String? code,
  }) => _json(
    'POST',
    '/auth/password',
    body: {
      'current_password': currentPassword,
      'new_password': newPassword,
      'code': ?code,
    },
  );

  Future<void> adminSetPassword(String userId, String newPassword) => _json(
    'POST',
    '/admin/users/${Uri.encodeComponent(userId)}/password',
    body: {'new_password': newPassword},
  );

  /// [password] is the admin's own.
  Future<void> adminDeleteUser(String userId, String password) => _json(
    'DELETE',
    '/admin/users/${Uri.encodeComponent(userId)}',
    body: {'password': password},
  );

  Future<void> adminResetTotp(String userId) =>
      _json('POST', '/admin/users/${Uri.encodeComponent(userId)}/totp/reset');

  Future<List<Me>> adminUsers() async =>
      (await _list('/admin/users')).map(Me.fromJson).toList();

  Future<Me> adminCreateUser({
    required String email,
    required String password,
    required String displayName,
    required bool admin,
  }) async => Me.fromJson(
    await _obj(
      'POST',
      '/admin/users',
      body: {
        'email': email,
        'password': password,
        'display_name': displayName,
        'admin': admin,
      },
    ),
  );

  // ---- Accounts ----

  Future<List<Account>> accounts() async =>
      (await _list('/accounts')).map(Account.fromJson).toList();

  Future<Account> addImapAccount({
    required String email,
    required String displayName,
    required ImapConfig config,
  }) async => Account.fromJson(
    await _obj(
      'POST',
      '/accounts',
      body: {
        'provider': config.pop3 ? 'pop3' : 'imap',
        'email': email,
        'display_name': displayName,
        'config': config.toJson(),
      },
    ),
  );

  /// An account at one server, by its address: [provider] is `jmap` or `ews`,
  /// [config] as in docs/dev/api.md (`JmapConfig`, `EwsConfig`).
  Future<Account> addServerAccount({
    required String provider,
    required String email,
    required String displayName,
    required Json config,
  }) async => Account.fromJson(
    await _obj(
      'POST',
      '/accounts',
      body: {
        'provider': provider,
        'email': email,
        'display_name': displayName,
        'config': config,
      },
    ),
  );

  Future<void> updateServerAccount(String id, Json config) =>
      _json('PUT', '/accounts/${Uri.encodeComponent(id)}/config', body: config);

  Future<void> deleteAccount(String id) =>
      _json('DELETE', '/accounts/${Uri.encodeComponent(id)}');

  /// Stored IMAP settings without the password, for the reconnect form.
  /// The raw JSON also carries settings the form does not edit.
  Future<Json> accountConfig(String id) =>
      _obj('GET', '/accounts/${Uri.encodeComponent(id)}/config');

  /// [config] over the stored settings in [base] (from [accountConfig]), so
  /// fields the form does not show survive. An empty password keeps the
  /// stored one while both hosts are unchanged.
  Future<void> updateAccountConfig(
    String id,
    ImapConfig config, {
    Json base = const {},
  }) {
    final next = config.toJson();
    return _json(
      'PUT',
      '/accounts/${Uri.encodeComponent(id)}/config',
      body: {
        ...base,
        ...next,
        'smtp': {
          if (base['smtp'] is Map<String, dynamic>) ...base['smtp'] as Json,
          ...next['smtp'] as Json,
        },
      },
    );
  }

  Future<SpamFilterStatus> spamFilter() async =>
      SpamFilterStatus.fromJson(await _obj('GET', '/spam-filter'));

  /// Sent messages waiting for an answer, the oldest first.
  Future<List<FollowUp>> followUps() async => [
    for (final j in await _list('/follow-ups')) FollowUp.fromJson(j),
  ];

  Future<void> removeFollowUp(String id) =>
      _json('DELETE', '/follow-ups/${Uri.encodeComponent(id)}');

  /// Addresses that may be further ones of the account.
  Future<List<String>> findAliases(String accountId) async => jStringList(
    await _obj('GET', '/accounts/${Uri.encodeComponent(accountId)}/aliases'),
    'found',
  );

  /// The account's further addresses.
  Future<Account> setAliases(String accountId, List<String> aliases) async =>
      Account.fromJson(
        await _obj(
          'PUT',
          '/accounts/${Uri.encodeComponent(accountId)}/aliases',
          body: {'aliases': aliases},
        ),
      );

  Future<SpamFilterStatus> setSpamFilter(String accountId, bool on) async =>
      SpamFilterStatus.fromJson(
        await _obj(
          'PUT',
          '/accounts/${Uri.encodeComponent(accountId)}/spam-filter',
          body: {'enabled': on},
        ),
      );

  /// Where to download the mail of an account, or of one folder, as one file,
  /// and how many messages it has. Good for a few minutes.
  Future<({Uri url, int messages})> exportMail(
    String accountId, {
    String? mailboxId,
  }) async {
    final j = await _obj(
      'POST',
      '/accounts/$accountId/export',
      body: {'mailbox_id': ?mailboxId},
    );
    return (
      url: uri('/export/${jString(j, 'ticket')}'),
      messages: jInt(j, 'messages'),
    );
  }

  /// What takes up space: per account, and the largest conversations.
  Future<({List<StorageUse> accounts, List<LargeThread> largest})>
  storage() async {
    final j = await _obj('GET', '/storage');
    return (
      accounts: [
        for (final x in j['accounts'] as List? ?? const <Object>[])
          StorageUse.fromJson(x as Json),
      ],
      largest: [
        for (final x in j['largest'] as List? ?? const <Object>[])
          LargeThread.fromJson(x as Json),
      ],
    );
  }

  /// How full an account is, in bytes; null when its provider does not say.
  Future<({int used, int limit})?> quota(String accountId) async {
    final j = await _obj(
      'GET',
      '/accounts/${Uri.encodeComponent(accountId)}/quota',
    );
    final q = j['quota'];
    return q is Json ? (used: jInt(q, 'used'), limit: jInt(q, 'limit')) : null;
  }

  /// Senders one can unsubscribe from, and of how many days their mail is
  /// counted.
  Future<({int days, List<Newsletter> list})> newsletters() async {
    final j = await _obj('GET', '/newsletters');
    return (
      days: jInt(j, 'days', 90),
      list: [
        for (final x in j['newsletters'] as List? ?? const <Object>[])
          Newsletter.fromJson(x as Json),
      ],
    );
  }

  /// The user goes on to unsubscribe in a mail or on a web page.
  Future<void> unsubscribeStarted(String accountId, String address) => _json(
    'POST',
    '/newsletters/started',
    body: {'account_id': accountId, 'address': address},
  );

  /// Makes a folder at the provider, in the folder [parentId] if given.
  Future<Mailbox> createFolder(
    String accountId,
    String name, {
    String? parentId,
  }) async => Mailbox.fromJson(
    await _obj(
      'POST',
      '/accounts/${Uri.encodeComponent(accountId)}/folders',
      body: {'name': name, 'parent_id': ?parentId},
    ),
  );

  Future<Mailbox> renameFolder(String id, String name) async =>
      Mailbox.fromJson(
        await _obj(
          'PUT',
          '/mailboxes/${Uri.encodeComponent(id)}',
          body: {'name': name},
        ),
      );

  Future<void> deleteFolder(String id) =>
      _json('DELETE', '/mailboxes/${Uri.encodeComponent(id)}');

  /// Files one message from elsewhere in a folder: `added`, `present` or
  /// `deleted` (only marked so in the file).
  Future<String> importMessage(
    String accountId,
    String mailboxId,
    Uint8List raw,
  ) async {
    final res = await _sendNow(
      'POST',
      '/accounts/${Uri.encodeComponent(accountId)}/import',
      query: {'mailbox_id': mailboxId},
      bytes: raw,
      contentType: 'message/rfc822',
      within: const Duration(minutes: 5),
    );
    return jString(jsonDecode(utf8.decode(res.bodyBytes)) as Json, 'result');
  }

  /// Asks the providers of [accounts] (null: all) for new mail and waits,
  /// for some seconds, for what comes of it.
  Future<List<Looked>> lookForMail(List<String>? accounts) async => asJsonList(
    (await _obj('POST', '/sync', body: {'accounts': accounts}))['accounts'],
  ).map(Looked.fromJson).toList();

  Future<String> serverVersion() async =>
      jString(await _obj('GET', '/version'), 'version');

  Future<void> syncAccount(String id) =>
      _json('POST', '/accounts/${Uri.encodeComponent(id)}/sync');

  /// False when the server has no client configured for [idp], or predates
  /// the endpoint (404).
  Future<bool> oauthConfigured(OAuthIdp idp) async {
    try {
      return jBool(
        await _obj('GET', '/oauth/${idp.slug}/status'),
        'configured',
      );
    } on NotFoundException {
      return false;
    }
  }

  Future<Uri> startOAuth(
    OAuthIdp idp, {
    String? redirectAfter,
    String? loginHint,
  }) async {
    final j = await _obj(
      'POST',
      '/oauth/${idp.slug}/start',
      body: {'redirect_after': ?redirectAfter, 'login_hint': ?loginHint},
    );
    return Uri.parse(jString(j, 'auth_url'));
  }

  Future<UpdateStatus> adminUpdate() async =>
      UpdateStatus.fromJson(await _obj('GET', '/admin/update'));

  Future<UpdateStatus> adminCheckUpdate() async =>
      UpdateStatus.fromJson(await _obj('POST', '/admin/update/check'));

  /// [action]: update or rollback. The server is away for a moment.
  Future<UpdateStatus> adminStartUpdate(String action) async =>
      UpdateStatus.fromJson(
        await _obj('POST', '/admin/update', body: {'action': action}),
      );

  Future<BackupStatus> adminBackups() async =>
      BackupStatus.fromJson(await _obj('GET', '/admin/backups'));

  Future<BackupInfo> adminBackupNow() async =>
      BackupInfo.fromJson(await _obj('POST', '/admin/backups'));

  /// Where to copy each backup; the server tries it first. An empty [secret]
  /// keeps the stored one.
  Future<void> adminSetBackupCopy({
    required bool s3,
    required String url,
    required String username,
    required String secret,
    required String region,
  }) => _json(
    'PUT',
    '/admin/backups/copy',
    body: {
      'kind': s3 ? 's3' : 'webdav',
      'url': url,
      'username': username,
      'secret': secret,
      'region': region,
    },
  );

  Future<void> adminStopBackupCopy() => _json('DELETE', '/admin/backups/copy');

  Future<Uint8List> adminBackupBytes(String name) async => (await _send(
    'GET',
    '/admin/backups/${Uri.encodeComponent(name)}',
  )).bodyBytes;

  Future<OAuthAdminConfig> adminOAuth(OAuthIdp idp) async =>
      OAuthAdminConfig.fromJson(await _obj('GET', '/admin/oauth/${idp.slug}'));

  Future<void> adminSetOAuth(
    OAuthIdp idp, {
    required String clientId,
    required String clientSecret,
    String? tenant,
  }) => _json(
    'PUT',
    '/admin/oauth/${idp.slug}',
    body: {
      'client_id': clientId,
      'client_secret': clientSecret,
      'tenant': ?tenant,
    },
  );

  Future<AiAdminConfig> adminAi() async =>
      AiAdminConfig.fromJson(await _obj('GET', '/admin/ai'));

  /// An empty [key] keeps the stored one. The server tries the model first,
  /// which can take most of a minute.
  Future<void> adminSetAi({
    required String url,
    required String model,
    required String key,
    bool writing = false,
  }) =>
      MailmuxApi(
        server: server,
        token: token,
        client: _client,
        timeout: const Duration(seconds: 70),
      )._json(
        'PUT',
        writing ? '/admin/ai/writing' : '/admin/ai',
        body: {'url': url, 'model': model, 'key': key},
      );

  Future<void> adminRemoveAi({bool writing = false}) =>
      _json('DELETE', writing ? '/admin/ai/writing' : '/admin/ai');

  // ---- Language model ----

  Future<AiStatus> aiStatus() async =>
      AiStatus.fromJson(await _obj('GET', '/ai'));

  /// A summary of a conversation in [lang], in parts as it is written.
  /// [host], here and below: where the user agreed to send mail to.
  Stream<String> aiSummary(String threadId, String lang, String host) =>
      _written('/ai/summary', {
        'thread_id': threadId,
        'lang': lang,
        'host': host,
      });

  /// The text of an answer to [messageId], or of a new message, in parts.
  Stream<String> aiDraft({
    String? messageId,
    String? likeTo,
    required String ask,
    required String lang,
    required String host,
  }) => _written('/ai/draft', {
    'message_id': ?messageId,
    'like_to': ?likeTo,
    'ask': ask,
    'lang': lang,
    'host': host,
  });

  /// Has a question about the mail answered: the messages found, then what
  /// each that helps says, by its number.
  Stream<String> aiAsk({
    required String question,
    required String lang,
    required String host,
    required void Function(List<AskSource>) onSources,
    required void Function(int n, String text) onNote,
  }) => _written(
    '/ai/ask',
    {'question': question, 'lang': lang, 'host': host},
    onOther: (j) {
      if (j['sources'] case final List<dynamic> l) {
        onSources([for (final s in l) AskSource.fromJson(s as Json)]);
      }
      if (j['note'] case final Json note) {
        onNote(jInt(note, 'n'), jString(note, 'text'));
      }
    },
  );

  /// The assistant's answer, in parts, with what it looks up and proposes on
  /// the way. The history goes back with the next message.
  Stream<String> aiChat({
    required String message,
    required List<dynamic> history,
    required String host,
    required void Function(List<dynamic>) onHistory,
    required void Function(ChatLookup) onUsed,
    required void Function(Proposal) onProposal,
  }) => _written(
    '/ai/chat',
    {'message': message, 'history': history, 'host': host},
    onOther: (j) {
      if (j['history'] case final List<dynamic> h) onHistory(h);
      if (j['used'] case final Json u) onUsed(ChatLookup.fromJson(u));
      if (j['proposal'] case final Json p) {
        if (Proposal.fromJson(p) case final p?) onProposal(p);
      }
    },
  );

  /// Does what the assistant proposed; returns how many were left out.
  Future<int> aiChatConfirm({
    required String action,
    required String label,
    required List<String> threadIds,
  }) async => jInt(
    await _obj(
      'POST',
      '/ai/chat/confirm',
      body: {'action': action, 'label': label, 'conversation_ids': threadIds},
    ),
    'skipped',
  );

  Future<AiPrivate> aiPrivate() async =>
      AiPrivate.fromJson(await _obj('GET', '/ai/private'));
  Future<void> setAiPrivate(AiPrivate p) =>
      _json('PUT', '/ai/private', body: p.toJson());

  Future<DigestState> digest() async =>
      DigestState.fromJson(await _obj('GET', '/ai/digest'));

  /// [host] is where the user agreed to send mail to.
  Future<void> digestAsk({
    required int days,
    required String lang,
    required String host,
  }) => _json(
    'POST',
    '/ai/digest',
    body: {'days': days, 'lang': lang, 'host': host},
  );

  /// One at [nextAt] and then every 24 hours.
  Future<void> digestDaily({
    required DateTime nextAt,
    required String lang,
    required String host,
  }) => _json(
    'PUT',
    '/ai/digest/daily',
    body: {
      'next_at': nextAt.toUtc().toIso8601String(),
      'lang': lang,
      'host': host,
    },
  );

  Future<void> digestDailyOff() => _json('DELETE', '/ai/digest/daily');
  Future<void> digestClear() => _json('DELETE', '/ai/digest');
  Future<void> digestSeen() => _json('POST', '/ai/digest/seen');

  /// Text the server streams as `data:` lines. Ends without error only when
  /// the server said it is complete.
  Stream<String> _written(
    String path,
    Json body, {
    void Function(Json)? onOther,
  }) async* {
    final req = http.Request('POST', uri(path));
    req.headers.addAll(authHeaders);
    req.headers['Content-Type'] = 'application/json';
    req.body = jsonEncode(body);
    try {
      final res = await _client.send(req).timeout(timeout);
      if (res.statusCode != 200) {
        final all = await http.Response.fromStream(res).timeout(timeout);
        final j = jsonDecode(utf8.decode(all.bodyBytes));
        throw ApiException.fromResponse(
          res.statusCode,
          j is Json ? jString(j, 'error') : '',
        );
      }
      // The server sends a sign of life every 15 seconds.
      final lines = res.stream
          .timeout(const Duration(seconds: 60))
          .transform(utf8.decoder)
          .transform(const LineSplitter());
      await for (final line in lines) {
        if (!line.startsWith('data:')) continue;
        final j = jsonDecode(line.substring(5));
        if (j is! Json) continue;
        final error = jString(j, 'error');
        if (error.isNotEmpty) throw AiException(error);
        if (jBool(j, 'done')) return;
        final text = jString(j, 'text');
        if (text.isEmpty) {
          onOther?.call(j);
        } else {
          yield text;
        }
      }
      throw const AiException('ai_broke_off');
    } on TimeoutException {
      throw const NetworkException('timeout');
    } on http.ClientException catch (e) {
      throw NetworkException(e.message);
    } on FormatException {
      throw const ServerException(200, 'invalid answer');
    }
  }

  Future<SsoAdminConfig> adminSso() async =>
      SsoAdminConfig.fromJson(await _obj('GET', '/admin/sso'));

  /// An empty [clientSecret] keeps the stored one.
  Future<void> adminSetSso({
    required String name,
    required String issuer,
    required String clientId,
    required String clientSecret,
  }) => _json(
    'PUT',
    '/admin/sso',
    body: {
      'name': name,
      'issuer': issuer,
      'client_id': clientId,
      'client_secret': clientSecret,
    },
  );

  Future<void> adminRemoveSso() => _json('DELETE', '/admin/sso');

  // ---- Mail ----

  Future<List<Mailbox>> mailboxes() async =>
      (await _list('/mailboxes')).map(Mailbox.fromJson).toList();

  Future<List<ThreadSummary>> threads({
    String? role,
    String? account,
    String? address,
    String? group,
    String? mailboxId,
    String? category,
    String? label,
    bool unread = false,
    bool oldest = false,
    String? before,
    String? beforeId,
    int limit = 50,
  }) async => (await _list(
    '/threads',
    query: {
      // Not roles, but views over every folder.
      if (role == 'snoozed' || role == 'starred')
        role!: 'true'
      else
        'role': role,
      'account': account,
      'address': address,
      'group': group,
      'mailbox_id': mailboxId,
      'category': category,
      'label': label,
      if (unread) 'unread': 'true',
      if (oldest) 'oldest': 'true',
      'before': before,
      'before_id': beforeId,
      'limit': '$limit',
    },
  )).map(ThreadSummary.fromJson).toList();

  /// Every conversation such a list would page through.
  Future<AllThreads> allThreads({
    String? role,
    String? account,
    String? address,
    String? group,
    String? mailboxId,
    String? category,
    String? label,
    bool unread = false,
    bool oldest = false,
  }) async => AllThreads.fromJson(
    await _obj(
      'GET',
      '/threads/ids',
      query: {
        if (role == 'snoozed' || role == 'starred')
          role!: 'true'
        else
          'role': role,
        'account': account,
        'address': address,
        'group': group,
        'mailbox_id': mailboxId,
        'category': category,
        'label': label,
        if (unread) 'unread': 'true',
        // There is a limit to how many can be selected.
        if (oldest) 'oldest': 'true',
      },
    ),
  );

  /// Every conversation a search by words finds.
  Future<AllThreads> allFound(
    String q, {
    String? account,
    String? address,
    String? group,
  }) async => AllThreads.fromJson(
    await _obj(
      'GET',
      '/search/ids',
      query: {
        'q': q,
        'account': account,
        'address': address,
        'group': group,
        'tz': await timeZoneFor(q),
      },
    ),
  );

  /// Runs [f] on as many of [ids] as the server takes at once.
  Future<void> _each<T>(
    List<T> ids,
    Future<void> Function(List<T>) f, {
    int size = 500,
    void Function(int done)? onProgress,
  }) async {
    for (var i = 0; i < ids.length; i += size) {
      if (i > 0) onProgress?.call(i);
      await f(ids.sublist(i, min(i + size, ids.length)));
    }
  }

  // ---- Mailmux labels ----

  Future<List<SenderEntry>> senders() async =>
      (await _list('/senders')).map(SenderEntry.fromJson).toList();

  /// Blocks or allows [pattern] (an address or `@domain`); returns how many
  /// messages already there it moved.
  Future<int> setSender(String pattern, String kind) async {
    final r = await _obj(
      'POST',
      '/senders',
      body: {'pattern': pattern, 'kind': kind},
    );
    return (r['moved'] as num?)?.toInt() ?? 0;
  }

  Future<void> removeSender(String pattern) =>
      _json('DELETE', '/senders/${Uri.encodeComponent(pattern)}');

  Future<List<MailLabel>> labels() async =>
      (await _list('/labels')).map(MailLabel.fromJson).toList();

  Future<MailLabel> createLabel(String name, {String? color}) async =>
      MailLabel.fromJson(
        await _obj('POST', '/labels', body: {'name': name, 'color': ?color}),
      );

  /// Renames or recolours; [clearColor] removes the colour.
  Future<MailLabel> updateLabel(
    String id, {
    String? name,
    String? color,
    bool clearColor = false,
  }) async => MailLabel.fromJson(
    await _obj(
      'PATCH',
      '/labels/${Uri.encodeComponent(id)}',
      body: {'name': ?name, if (clearColor) 'color': null else 'color': ?color},
    ),
  );

  Future<void> deleteLabel(String id) =>
      _json('DELETE', '/labels/${Uri.encodeComponent(id)}');

  /// Puts the label on these conversations ([add]) or takes it off.
  Future<void> applyLabel(
    List<String> threadIds,
    String labelId, {
    required bool add,
  }) => _each(
    threadIds,
    (ids) => _change('/threads/labels', {
      'thread_ids': ids,
      'label_id': labelId,
      'add': add,
    }),
  );

  /// Own inbox tabs and senders with a fixed one.
  Future<MailTabs> tabs() async {
    final r = await _obj('GET', '/tabs');
    return MailTabs(
      tabs: [
        for (final t in r['tabs'] as List? ?? const [])
          MailTab.fromJson(t as Json),
      ],
      senders: [
        for (final s in r['senders'] as List? ?? const [])
          (address: jString(s as Json, 'address'), tab: jString(s, 'tab')),
      ],
      quiet: (r['quiet'] as List?)?.cast<String>().toSet(),
    );
  }

  /// Whether new mail in [tab] notifies.
  Future<void> setTabQuiet(String tab, bool quiet) =>
      _json('POST', '/tabs/quiet', body: {'tab': tab, 'quiet': quiet});

  Future<MailTab> createTab(String name) async =>
      MailTab.fromJson(await _obj('POST', '/tabs', body: {'name': name}));

  Future<void> renameTab(String id, String name) =>
      _json('PATCH', '/tabs/${Uri.encodeComponent(id)}', body: {'name': name});

  Future<void> deleteTab(String id) =>
      _json('DELETE', '/tabs/${Uri.encodeComponent(id)}');

  /// Shows these conversations in [tab] (null: where they go by themselves),
  /// with [senders] all mail of who wrote in them too.
  Future<void> moveToTab(
    List<String> threadIds,
    String? tab, {
    bool senders = false,
  }) => _each(
    threadIds,
    (ids) => _json(
      'POST',
      '/threads/tab',
      body: {'thread_ids': ids, 'tab': tab, 'senders': senders},
    ),
  );

  Future<void> setSenderTab(String address, String? tab) =>
      _json('POST', '/tabs/senders', body: {'address': address, 'tab': tab});

  // ---- Account groups ----

  /// The user's synced UI preferences.
  Future<UiPrefsDoc> prefs() async =>
      UiPrefsDoc.fromJson(await _obj('GET', '/prefs'));

  /// Merges [patch] (RFC 7396: null removes a key) into the preferences.
  Future<UiPrefsDoc> patchPrefs(Json patch) async =>
      UiPrefsDoc.fromJson(await _obj('PATCH', '/prefs', body: patch));

  // ---- Rules ----

  Future<List<MailRule>> rules() async =>
      (await _list('/rules')).map(MailRule.fromJson).toList();

  Future<MailRule> createRule(Json input) async =>
      MailRule.fromJson(await _obj('POST', '/rules', body: input));

  Future<MailRule> updateRule(String id, Json input) async => MailRule.fromJson(
    await _obj('PUT', '/rules/${Uri.encodeComponent(id)}', body: input),
  );

  /// Sets the order rules run in; [ids] lists every rule.
  Future<List<MailRule>> reorderRules(List<String> ids) async =>
      asJsonList(await _json('PUT', '/rules/order', body: {'ids': ids}))
          .map(MailRule.fromJson)
          .toList();

  Future<void> deleteRule(String id) =>
      _json('DELETE', '/rules/${Uri.encodeComponent(id)}');

  /// Runs a rule over the mail already there; returns how many messages matched.
  Future<int> applyRule(String id) async => jInt(
    await _obj('POST', '/rules/${Uri.encodeComponent(id)}/apply'),
    'matched',
  );

  /// Imports filters as rules. [format] is `gmail` (the XML export) or
  /// `thunderbird` (msgFilterRules.dat); [text] is the file's content.
  Future<RuleImportResult> importFilters(
    String format,
    String text, {
    String? accountId,
  }) async => RuleImportResult.fromJson(
    await _obj(
      'POST',
      '/rules/import',
      body: {'format': format, 'text': text, 'account_id': accountId},
    ),
  );

  Future<List<AccountGroup>> accountGroups() async =>
      (await _list('/account-groups')).map(AccountGroup.fromJson).toList();

  static List<Json> _addresses(List<GroupAddress> l) => [
    for (final a in l) {'account_id': a.accountId, 'address': a.address},
  ];

  static Json _groupBody(
    String name,
    List<String> accountIds,
    List<GroupAddress> addresses,
  ) => {
    'name': name,
    'account_ids': accountIds,
    'addresses': _addresses(addresses),
  };

  Future<AccountGroup> createAccountGroup(
    String name,
    List<String> accountIds,
    List<GroupAddress> addresses,
  ) async => AccountGroup.fromJson(
    await _obj(
      'POST',
      '/account-groups',
      body: _groupBody(name, accountIds, addresses),
    ),
  );

  Future<AccountGroup> updateAccountGroup(
    String id,
    String name,
    List<String> accountIds,
    List<GroupAddress> addresses,
  ) async => AccountGroup.fromJson(
    await _obj(
      'PUT',
      '/account-groups/${Uri.encodeComponent(id)}',
      body: _groupBody(name, accountIds, addresses),
    ),
  );

  Future<List<AccountGroup>> reorderAccountGroups(List<String> ids) async =>
      asJsonList(
        await _json('PUT', '/account-groups/order', body: {'ids': ids}),
      ).map(AccountGroup.fromJson).toList();

  Future<void> deleteAccountGroup(String id) =>
      _json('DELETE', '/account-groups/${Uri.encodeComponent(id)}');

  Future<List<MessageRow>> thread(String id) async =>
      (await _list('/threads/${Uri.encodeComponent(id)}'))
          .map(MessageRow.fromJson)
          .toList();

  /// With [images] the server fetches remote images into the HTML.
  Future<MessageBody> message(String id, {bool images = false}) async =>
      MessageBody.fromJson(
        await _obj(
          'GET',
          '/messages/${Uri.encodeComponent(id)}',
          query: images ? {'images': 'true'} : null,
        ),
      );

  /// The mail attached to a message: [id] is `message.part`.
  Future<AttachedMail> attachedMail(String id, {bool images = false}) async =>
      AttachedMail.fromJson(
        await _obj(
          'GET',
          '/messages/${Uri.encodeComponent(id)}/mail',
          query: images ? {'images': 'true'} : null,
        ),
      );

  /// One-click unsubscribe: the server asks the sender.
  Future<void> unsubscribe(String messageId) =>
      _obj('POST', '/messages/${Uri.encodeComponent(messageId)}/unsubscribe');

  /// The user's own OpenPGP keys.
  Future<List<PgpKey>> pgpKeys() async =>
      (await _list('/keys')).map(PgpKey.fromJson).toList();

  Future<PgpKey> addPgpKey(String key, String passphrase) async =>
      PgpKey.fromJson(
        await _obj(
          'POST',
          '/keys',
          body: {'key': key, 'passphrase': passphrase},
        ),
      );

  /// Which of [addresses] mail cannot be encrypted to. Looks up keys that are
  /// not known yet.
  Future<List<String>> pgpMissing(List<String> addresses) async => jStringList(
    await _obj('POST', '/keys/people', body: {'addresses': addresses}),
    'missing',
  );

  /// Takes the public [key] of somebody else.
  Future<void> giveKey(String address, String key) =>
      _obj('PUT', '/keys/people', body: {'address': address, 'key': key});

  Future<PgpKey> newPgpKey(String address, String name) async =>
      PgpKey.fromJson(
        await _obj(
          'POST',
          '/keys/new',
          body: {'address': address, 'name': name},
        ),
      );

  /// The whole key as a file, locked with [passphrase].
  Future<String> exportPgpKey(String fingerprint, String passphrase) async =>
      jString(
        await _obj(
          'POST',
          '/keys/${Uri.encodeComponent(fingerprint)}/export',
          body: {'passphrase': passphrase},
        ),
        'key',
      );

  Future<void> removePgpKey(String fingerprint) =>
      _json('DELETE', '/keys/${Uri.encodeComponent(fingerprint)}');

  /// Looks up the OpenPGP key of a signed message's sender: whether one is
  /// published, and what the signature is worth now.
  /// `enclosed` is the key that came with the message and made the signature;
  /// with [accept], its fingerprint, it is taken for the sender's.
  Future<({bool found, String status, String? enclosed})> findSigningKey(
    String messageId, {
    String? accept,
  }) async {
    final j = await _obj(
      'POST',
      '/messages/${Uri.encodeComponent(messageId)}/signature/key',
      query: {'accept': ?accept},
    );
    final signature = j['signature'];
    return (
      found: j['found'] == true,
      enclosed: jStringOrNull(j, 'enclosed'),
      status: signature is Map<String, dynamic>
          ? jString(signature, 'status')
          : '',
    );
  }

  /// Answers the invitation in a message: mails its organizer.
  Future<void> answerInvite(
    String messageId,
    String answer, {
    required String subject,
  }) => _obj(
    'POST',
    '/messages/${Uri.encodeComponent(messageId)}/invite/answer',
    body: {'answer': answer, 'subject': subject},
  );

  /// Sends the read receipt that a message asks for, or settles that none is.
  Future<void> answerReceipt(
    String messageId, {
    required bool send,
    required String subject,
    required String text,
  }) => _obj(
    'POST',
    '/messages/${Uri.encodeComponent(messageId)}/receipt',
    body: {'send': send, 'subject': subject, 'text': text},
  );

  /// Whether a message the user sent was opened, null when it was sent
  /// without asking for that.
  Future<SentOpens?> opens(String messageId) async => SentOpens.fromJson(
    await _json('GET', '/messages/${Uri.encodeComponent(messageId)}/opens'),
  );

  /// Uploads a file for a draft: an attachment or an inline image.
  Future<Attachment> upload(
    Uint8List bytes, {
    required String filename,
    required String contentType,
  }) async {
    final res = await _send(
      'POST',
      '/uploads',
      query: {'filename': filename},
      bytes: bytes,
      contentType: contentType,
    );
    return Attachment.fromJson(jsonDecode(utf8.decode(res.bodyBytes)) as Json);
  }

  /// Keeps a picture (`background`) or `font` for the user's theme and
  /// returns the hash it is known by.
  Future<String> putThemeFile(String kind, Uint8List bytes) async {
    final res = await _send('PUT', '/theme/$kind', bytes: bytes);
    return jString(jsonDecode(utf8.decode(res.bodyBytes)) as Json, 'hash');
  }

  Future<Uint8List> themeFile(String kind, String hash) async => (await _send(
    'GET',
    '/theme/$kind/${Uri.encodeComponent(hash)}',
  )).bodyBytes;

  Future<void> deleteThemeFile(String kind, String hash) =>
      _json('DELETE', '/theme/$kind/${Uri.encodeComponent(hash)}');

  /// What the last notifications about new mail are for, newest first.
  Future<List<MailNotice>> mailNotices() async =>
      (await _list('/push/mail')).map(MailNotice.fromJson).toList();

  /// The sender picture for [email] (a PNG), or null for the letter circle.
  /// Brand logos and site icons only when [verified] (the sender passed DMARC).
  Future<Uint8List?> avatar(String email, {bool verified = false}) async {
    try {
      return (await _send(
        'GET',
        '/avatars',
        query: {'email': email, if (verified) 'verified': 'true'},
      )).bodyBytes;
    } on NotFoundException {
      return null;
    }
  }

  /// Copies [messageId]'s files (or, [asAttachment], the whole message as
  /// an `.eml`) into new uploads for a forward. Also returns the names of
  /// files left out for size and for a virus.
  Future<ForwardFiles> forwardFiles(
    String messageId, {
    bool asAttachment = false,
  }) async {
    final j = await _obj(
      'POST',
      '/messages/${Uri.encodeComponent(messageId)}/forward-files',
      body: {'as_attachment': asAttachment},
    );
    return (
      attachments: [
        for (final a in (j['attachments'] as List? ?? const []))
          Attachment.fromJson(a as Json),
      ],
      skipped: [for (final s in (j['skipped'] as List? ?? const [])) '$s'],
      infected: [for (final s in (j['infected'] as List? ?? const [])) '$s'],
    );
  }

  /// The whole message as it came (`.eml`).
  Future<Uint8List> messageRaw(String id) async =>
      (await _send('GET', '/messages/$id/raw')).bodyBytes;

  Future<Uint8List> uploadBytes(String uploadId) async => (await _send(
    'GET',
    '/uploads/${Uri.encodeComponent(uploadId)}',
  )).bodyBytes;

  /// A [ConflictException] if the server finds a virus in it, unless
  /// [infected] files are wanted too.
  Future<Uint8List> attachment(
    String messageId,
    int partIndex, {
    bool infected = false,
  }) async => (await _send(
    'GET',
    '/messages/${Uri.encodeComponent(messageId)}/attachments/$partIndex',
    query: {if (infected) 'infected': 'true'},
  )).bodyBytes;

  /// The files [parts] in one zip file; a [ConflictException] if the server
  /// finds a virus in one.
  Future<Uint8List> attachmentsZip(String messageId, List<int> parts) async =>
      (await _send(
        'GET',
        '/messages/${Uri.encodeComponent(messageId)}/attachments.zip',
        query: {'parts': parts.join(',')},
      )).bodyBytes;

  /// A small copy of an attached picture.
  Future<Uint8List> attachmentThumbnail(
    String messageId,
    int partIndex,
  ) async => (await _send(
    'GET',
    '/messages/${Uri.encodeComponent(messageId)}/attachments/$partIndex/thumbnail',
  )).bodyBytes;

  /// The text of an Office or text attachment (null if it has none), and
  /// whether it is only the start.
  Future<({String? text, bool cut})> attachmentText(
    String messageId,
    int partIndex,
  ) async {
    final j = await _obj(
      'GET',
      '/messages/${Uri.encodeComponent(messageId)}/attachments/$partIndex/text',
    );
    return (text: jStringOrNull(j, 'text'), cut: jBool(j, 'cut'));
  }

  /// What the server's virus scanner says about each attachment.
  Future<Map<int, FileCheck>> scanAttachments(String messageId) async {
    final j = await _obj(
      'GET',
      '/messages/${Uri.encodeComponent(messageId)}/viruses',
    );
    return {
      for (final f in asJsonList(j['files']))
        jInt(f, 'part_index'): FileCheck.fromJson(f),
    };
  }

  Future<void> setFlags(
    String messageId, {
    required String thread,
    bool? seen,
    bool? flagged,
  }) => _change('/messages/${Uri.encodeComponent(messageId)}/flags', {
    'seen': ?seen,
    'flagged': ?flagged,
  }, thread: thread);

  /// Thread-level read/star (`seen` applies to all messages; starring flags the newest).
  Future<void> setThreadFlags(String threadId, {bool? seen, bool? flagged}) =>
      _change('/threads/${Uri.encodeComponent(threadId)}/flags', {
        'seen': ?seen,
        'flagged': ?flagged,
      });

  /// The same for several. Returns those it changed.
  Future<List<String>> setManyFlags(
    List<String> threadIds, {
    bool? seen,
    bool? flagged,
    void Function(int done)? onProgress,
  }) async {
    final changed = <String>[];
    await _each(threadIds, onProgress: onProgress, (ids) async {
      final j = await _change('/threads/flags', {
        'thread_ids': ids,
        'seen': ?seen,
        'flagged': ?flagged,
      });
      changed.addAll(j['queued'] == true ? ids : jStringList(j, 'threads'));
    });
    return changed;
  }

  /// Recipient suggestions for what the user is typing.
  Future<List<Contact>> suggestContacts(String q, {int limit = 8}) async =>
      (await _list(
        '/contacts',
        query: {'q': q, 'limit': '$limit'},
      )).map(Contact.fromJson).toList();

  /// Take [email] out of the address book and suggestions.
  Future<void> hideContact(String email) =>
      _json('DELETE', '/contacts/${Uri.encodeComponent(email)}');

  /// A page of the address book; [saved] keeps only the user's own entries,
  /// [written] only people the user wrote to, the most often first.
  Future<List<Contact>> contactBook({
    String q = '',
    bool saved = false,
    bool written = false,
    int limit = 200,
    int offset = 0,
  }) async => (await _list(
    '/contacts/book',
    query: {
      'q': q,
      'saved': '$saved',
      'written': '$written',
      'limit': '$limit',
      'offset': '$offset',
    },
  )).map(Contact.fromJson).toList();

  /// Add [email] to the address book, or rename it. An empty [name] hands
  /// the name back to what mail says.
  Future<Contact> saveContact(
    String email,
    String name, {
    List<String>? others,
    bool saved = true,
  }) async => Contact.fromJson(
    await _obj(
      'PUT',
      '/contacts/${Uri.encodeComponent(email)}',
      body: {'name': name, 'others': ?others, if (!saved) 'saved': false},
    ),
  );

  /// Contacts that may be one person, the most used address first.
  Future<List<List<Contact>>> contactDuplicates() async {
    try {
      final r = jsonDecode(
        utf8.decode((await _send('GET', '/contacts/duplicates')).bodyBytes),
      );
      return [
        for (final l in r as List)
          [for (final c in l as List) Contact.fromJson(asJson(c))],
      ];
    } on NotFoundException {
      return const [];
    }
  }

  /// The out-of-office reply, null when it was never set up.
  Future<Away?> away() async {
    final j = await _json('GET', '/away');
    return j is Json ? Away.fromJson(j) : null;
  }

  Future<void> setAway(Away a) => _obj(
    'PUT',
    '/away',
    body: {
      'enabled': a.enabled,
      'starts': a.starts.toUtc().toIso8601String(),
      'ends': a.ends.toUtc().toIso8601String(),
      'subject': a.subject,
      'text': a.text,
      'accounts': a.accounts,
      'addresses': _addresses(a.addresses),
      'known_only': a.knownOnly,
    },
  );

  /// The accounts whose calendars events are added to, the main one first.
  Future<List<CalendarTarget>> calendars() async {
    try {
      return (await _list('/calendars')).map(CalendarTarget.fromJson).toList();
    } on NotFoundException {
      // A server from before there could be several.
      final j = await _json('GET', '/calendar');
      return [if (j is Json) CalendarTarget.fromJson(j)];
    }
  }

  Future<CalendarTarget> connectCalendar(
    String url,
    String username,
    String password,
  ) async => CalendarTarget.fromJson(
    await _obj(
      'PUT',
      '/calendar',
      body: {'url': url, 'username': username, 'password': password},
    ),
  );

  /// Changes the settings of [t]: the calendar events go to, whether those
  /// in new mail are added without being asked ([auto]), and the mail
  /// accounts whose events go there. [main] makes it the main one.
  Future<void> changeCalendar(
    CalendarTarget t, {
    String? calendar,
    bool? auto,
    List<String>? accounts,
    List<GroupAddress>? addresses,
    bool main = false,
  }) => _obj(
    'POST',
    '/calendar/choose',
    body: {
      if (t.id.isNotEmpty) 'id': t.id,
      'calendar': ?calendar,
      'auto': ?auto,
      'accounts': ?accounts,
      if (addresses != null) 'addresses': _addresses(addresses),
      if (main) 'main': true,
    },
  );

  /// The consent page for adding events to a Google or Outlook calendar.
  Future<Uri> startCalendarSignIn(OAuthIdp idp, {String? loginHint}) async =>
      Uri.parse(
        jString(
          await _obj(
            'POST',
            '/calendar/${idp.name}',
            body: {'login_hint': ?loginHint},
          ),
          'auth_url',
        ),
      );

  Future<void> disconnectCalendar(CalendarTarget t) =>
      _obj('DELETE', '/calendar', query: {if (t.id.isNotEmpty) 'id': t.id});

  /// Brings the calendar in line with the message's event. `result` is
  /// `added`, `updated`, `removed`, `absent` or `outdated`.
  /// With [booking], the message's booking with that index. [to] is a
  /// calendar the user chose; else the server knows where it belongs.
  Future<CalendarResult> eventToCalendar(
    String messageId, {
    int? booking,
    CalendarChoice? to,
  }) async {
    final what = booking == null ? 'invite' : 'bookings/$booking';
    final j = await _obj(
      'POST',
      '/messages/${Uri.encodeComponent(messageId)}/$what/calendar',
      query: _to(to),
    );
    return _calendarResult(j);
  }

  /// Adds an event made out of the message's plan number [plan]. Without
  /// [allDay], [start] and [end] are moments.
  Future<CalendarResult> planToCalendar(
    String messageId,
    int plan, {
    required String title,
    required DateTime start,
    required DateTime end,
    required bool allDay,
    String location = '',
    CalendarChoice? to,
  }) async {
    String at(DateTime t) => allDay
        ? t.toIso8601String().substring(0, 10)
        : t.toUtc().toIso8601String();
    final j = await _obj(
      'POST',
      '/messages/${Uri.encodeComponent(messageId)}/plans/$plan/calendar',
      query: _to(to),
      body: {
        'title': title,
        'start': at(start),
        'end': at(end),
        if (location.isNotEmpty) 'location': location,
      },
    );
    return _calendarResult(j);
  }

  static Map<String, String> _to(CalendarChoice? c) => {
    if (c != null) ...{'target': c.target, 'calendar': c.calendar},
  };

  static CalendarResult _calendarResult(Json j) => (
    result: jString(j, 'result'),
    calendar: jString(j, 'calendar'),
    movedFrom: jStringOrNull(j, 'moved_from'),
  );

  /// Address books read from CardDAV servers.
  /// Where assistants connect.
  String get mcpAddress =>
      server.replace(path: '${server.path}/mcp').toString();

  Future<List<Agent>> agents() async =>
      (await _list('/agents')).map(Agent.fromJson).toList();

  Json _agentBody(
    String name,
    List<String>? accountIds,
    List<GroupAddress> addresses,
    List<String>? labelIds,
    bool canChange,
  ) => {
    'name': name,
    'account_ids': accountIds,
    if (addresses.isNotEmpty) 'addresses': _addresses(addresses),
    'label_ids': labelIds,
    'can_change': canChange,
  };

  /// [accountIds] null: every account; [labelIds] null: any mail in them.
  Future<NewAgent> createAgent(
    String name,
    List<String>? accountIds, {
    List<GroupAddress> addresses = const [],
    List<String>? labelIds,
    bool canChange = false,
  }) async {
    final j = await _obj(
      'POST',
      '/agents',
      body: _agentBody(name, accountIds, addresses, labelIds, canChange),
    );
    return (agent: Agent.fromJson(asJson(j['agent'])), key: jString(j, 'key'));
  }

  String _agentRequest(String id) =>
      '/agents/requests/${Uri.encodeComponent(id)}';

  Future<AgentRequest> agentRequest(String id) async {
    final j = await _obj('GET', _agentRequest(id));
    return (name: jString(j, 'name'), to: jStringOrNull(j, 'to'));
  }

  /// Lets the assistant in; returns where to send the browser.
  Future<String> approveAgent(
    String id,
    String name,
    List<String>? accountIds, {
    List<GroupAddress> addresses = const [],
    List<String>? labelIds,
    bool canChange = false,
  }) async => jString(
    await _obj(
      'POST',
      _agentRequest(id),
      body: _agentBody(name, accountIds, addresses, labelIds, canChange),
    ),
    'url',
  );

  Future<String> denyAgent(String id) async =>
      jString(await _obj('DELETE', _agentRequest(id)), 'url');

  Future<void> setAgentCanChange(String id, bool canChange) => _obj(
    'PATCH',
    '/agents/${Uri.encodeComponent(id)}',
    body: {'can_change': canChange},
  );

  Future<void> removeAgent(String id) =>
      _obj('DELETE', '/agents/${Uri.encodeComponent(id)}');

  Future<List<CardDavSource>> cardDavSources() async =>
      (await _list('/carddav')).map(CardDavSource.fromJson).toList();

  /// Adds a CardDAV account, or replaces the password of an existing one.
  Future<CardDavSource> addCardDav(
    String url,
    String username,
    String password,
  ) async => CardDavSource.fromJson(
    await _obj(
      'POST',
      '/carddav',
      body: {'url': url, 'username': username, 'password': password},
    ),
  );

  Future<CardDavSource> syncCardDav(String id) async => CardDavSource.fromJson(
    await _obj('POST', '/carddav/${Uri.encodeComponent(id)}/sync'),
  );

  Future<CardDavSource> setCardDavWriteBack(String id, bool on) async =>
      CardDavSource.fromJson(
        await _obj(
          'PATCH',
          '/carddav/${Uri.encodeComponent(id)}',
          body: {'write_back': on},
        ),
      );

  Future<void> removeCardDav(String id) =>
      _obj('DELETE', '/carddav/${Uri.encodeComponent(id)}');

  Future<List<ContactGroup>> contactGroups() async =>
      (await _list('/contact-groups')).map(ContactGroup.fromJson).toList();

  Future<ContactGroup> createContactGroup(
    String name,
    List<String> members,
  ) async => ContactGroup.fromJson(
    await _obj(
      'POST',
      '/contact-groups',
      body: {'name': name, 'members': members},
    ),
  );

  Future<ContactGroup> updateContactGroup(
    String id, {
    String? name,
    List<String>? members,
  }) async => ContactGroup.fromJson(
    await _obj(
      'PATCH',
      '/contact-groups/${Uri.encodeComponent(id)}',
      body: {'name': ?name, 'members': ?members},
    ),
  );

  Future<void> deleteContactGroup(String id) =>
      _json('DELETE', '/contact-groups/${Uri.encodeComponent(id)}');

  /// Save every address of a vCard file; returns how many were saved.
  /// A vCard file: its [text], or the [file] when it is in some old charset.
  Future<int> importVcard({String? text, Uint8List? file}) async {
    final r = await _obj(
      'POST',
      '/contacts/import',
      body: {'text': ?text, if (file != null) 'data': base64Encode(file)},
    );
    return (r['imported'] as num?)?.toInt() ?? 0;
  }

  /// The address book, or a list of it, as a vCard file.
  Future<Uint8List> exportVcard({
    bool saved = false,
    bool written = false,
  }) async => (await _send(
    'GET',
    '/contacts/export',
    query: {if (saved) 'saved': 'true', if (written) 'written': 'true'},
  )).bodyBytes;

  /// Archive/trash/spam/inbox/move whole conversations.
  Future<ThreadActionResult> threadActions(
    List<String> threadIds,
    ThreadOp op, {
    String? mailboxId,
    bool stays = false,
    void Function(int done)? onProgress,
  }) async {
    final parts = <ThreadActionResult>[];
    await _each(
      threadIds,
      onProgress: onProgress,
      (ids) async => parts.add(await _act(ids, op, mailboxId, stays)),
    );
    return ThreadActionResult.all(parts);
  }

  Future<ThreadActionResult> _act(
    List<String> threadIds,
    ThreadOp op,
    String? mailboxId,
    bool stays,
  ) async {
    final body = {
      'thread_ids': threadIds,
      'op': op.name,
      'mailbox_id': ?mailboxId,
    };
    // Not something to do unseen, hours later.
    if (op == ThreadOp.destroy) {
      return ThreadActionResult.fromJson(
        await _obj('POST', '/threads/actions', body: body),
      );
    }
    final j = await _change('/threads/actions', body, stays: stays);
    return j['queued'] == true
        ? ThreadActionResult(changed: threadIds.length, queued: true)
        : ThreadActionResult.fromJson(j);
  }

  /// Puts messages back where they were: [moves] is [ThreadActionResult.undo].
  /// What its server is still moving is tried again for [patience].
  Future<void> restore(
    List<Object?> moves, {
    void Function(int left)? onProgress,
    Duration patience = const Duration(minutes: 10),
  }) async {
    final since = DateTime.now();
    var left = moves;
    while (true) {
      final again = <Object?>[];
      await _each(left, size: 2000, (part) async {
        final j = await _obj('POST', '/threads/restore', body: {'moves': part});
        again.addAll(j['left'] as List? ?? const []);
      });
      left = again;
      if (left.isEmpty) return;
      if (DateTime.now().difference(since) > patience) {
        throw const UpstreamException('the mail server is still busy');
      }
      onProgress?.call(left.length);
      await Future<void>.delayed(const Duration(seconds: 1));
    }
  }

  /// Deletes for good everything in [role] (`trash` or `spam`).
  Future<ThreadActionResult> emptyMailbox(
    String role, {
    String? accountId,
    String? address,
    String? groupId,
  }) async {
    var changed = 0;
    while (true) {
      final r = ThreadActionResult.fromJson(
        await _obj(
          'POST',
          '/mailboxes/empty',
          body: {
            'role': role,
            'account': ?accountId,
            'address': ?address,
            'group': ?groupId,
          },
        ),
      );
      changed += r.changed;
      if (!r.more) {
        return ThreadActionResult(changed: changed, skipped: r.skipped);
      }
    }
  }

  /// Snoozes threads until [until]; null brings them back now.
  Future<void> snoozeThreads(List<String> threadIds, DateTime? until) => _each(
    threadIds,
    (ids) => _change('/threads/snooze', {
      'thread_ids': ids,
      'until': until?.toUtc().toIso8601String(),
    }),
  );

  /// Mutes threads (they leave the inbox, and so does new mail in them) or
  /// unmutes them. Returns the ones taken out of the inbox, or null when the
  /// server is away and this waits.
  Future<List<String>?> muteThreads(List<String> threadIds, bool muted) async {
    List<String>? archived = [];
    await _each(threadIds, (ids) async {
      final j = await _change('/threads/mute', {
        'thread_ids': ids,
        'muted': muted,
      });
      if (j['queued'] == true) {
        archived = null;
      } else {
        archived?.addAll(jStringList(j, 'archived'));
      }
    });
    return archived;
  }

  /// Writes the user's note on a conversation; an empty one removes it.
  Future<void> setNote(String threadId, String note) => _json(
    'PUT',
    '/threads/${Uri.encodeComponent(threadId)}/note',
    body: {'note': note},
  );

  /// Joins conversations into one. Returns its id and what [arrangeThreads]
  /// takes to undo it.
  Future<Arranged> mergeThreads(List<String> threadIds) async =>
      Arranged.fromJson(
        await _obj('POST', '/threads/merge', body: {'thread_ids': threadIds}),
      );

  /// Makes a message, with the replies to it, a conversation of its own.
  Future<Arranged> splitThread(String messageId) async => Arranged.fromJson(
    await _obj('POST', '/threads/split', body: {'message_id': messageId}),
  );

  /// Takes back a merge or a split.
  Future<void> arrangeThreads(Map<String, dynamic> undo) =>
      _obj('POST', '/threads/arrange', body: undo);

  /// Calls a webhook with an example. Returns what went wrong, or null.
  Future<String?> testWebhook(String url) async => jStringOrNull(
    await _obj('POST', '/rules/webhook/test', body: {'url': url}),
    'error',
  );

  /// Gmail-syntax search, newest first. Page with the `lastDateRaw` and `id`
  /// of the last thread already shown, like [threads].
  Future<SearchResult> search(
    String q, {
    int limit = 50,
    String? before,
    String? beforeId,
    String? account,
    String? address,
    String? group,
    bool meaning = false,
  }) async => SearchResult.fromJson(
    await _obj(
      'GET',
      '/search',
      query: {
        'q': q,
        'limit': '$limit',
        'before': ?before,
        'before_id': ?beforeId,
        'account': ?account,
        'address': ?address,
        'group': ?group,
        if (meaning) 'meaning': 'true',
        'tz': ?await timeZoneFor(q),
      },
    ),
  );

  /// Files of the mail that [q] finds (all of it when empty), newest first.
  Future<List<AttachedFile>> files({
    String q = '',
    String? kind,
    String? account,
    String? address,
    String? group,
    AttachedFile? after,
    int limit = 50,
  }) async {
    final list = await _list(
      '/files',
      query: {
        'limit': '$limit',
        if (q.isNotEmpty) 'q': q,
        'tz': ?await timeZoneFor(q),
        'kind': ?kind,
        'account': ?account,
        'address': ?address,
        'group': ?group,
        if (after != null) ...{
          'before': after.date,
          'before_id': after.messageId,
          'before_n': '${after.n}',
        },
      },
    );
    return [for (final j in list) AttachedFile.fromJson(j)];
  }

  /// Unread inbox conversations per account and group.
  Future<UnreadCounts> unread() async =>
      UnreadCounts.fromJson(await _obj('GET', '/unread'));

  /// Sends now, after [delaySecs] (undo window) or at [sendAt].
  Future<SendResult> send(
    SendRequest req, {
    int? delaySecs,
    DateTime? sendAt,
    String? clientId,
    List<String> replaces = const [],
  }) async => _sendResult(
    await _json(
      'POST',
      '/send',
      body: {
        ...req.toJson(),
        ..._timing(delaySecs, sendAt),
        ..._once(clientId, replaces),
      },
    ),
  );

  /// [id] is this device's own for the message, so that asking again after
  /// no answer came does not send it twice.
  static Json _once(String? id, List<String> replaces) => {
    'client_id': ?id,
    if (replaces.isNotEmpty) 'replaces': replaces,
  };

  /// Hands in what was written without the server, in order. Returns how
  /// many messages are on their way, and how many could not be sent and are
  /// drafts again.
  Future<(int, int)> sendLetters() async {
    final letters = offline?.letters;
    var sent = 0, failed = 0;
    if (letters == null || letters.sending != null) return (sent, failed);
    try {
      for (var letter in letters.due) {
        letters.sending = letter.id;
        try {
          if (!letter.send) {
            await _uploadDraft(letter);
            letters.remove(letter.id);
            continue;
          }
          final late = letter.sendAt == null
              ? null
              : DateTime.now().difference(letter.sendAt!);
          if (late != null && late > _tooLate) {
            // It may no longer be true: the user decides.
            letters.replace(letter, letter.asDraft());
            failed++;
            continue;
          }
          final due = late != null && !late.isNegative;
          letters.put(letter = letter.asTried());
          await _sendNow(
            'POST',
            '/send',
            body: {
              ...letter.content,
              ..._timing(null, due ? null : letter.sendAt),
              ..._once(letter.id, letter.replaces),
            },
          );
          letters.remove(letter.id);
          sent++;
          await _dropDraft(letter);
        } on NetworkException {
          break;
        } on UnauthorizedException {
          break;
        } on RateLimitedException {
          break;
        } on ServerException {
          letters.refuse(letter.id);
        } on ApiException {
          if (letter.send) {
            // Refused, or an earlier version did go out: nothing is lost,
            // and what the user sends next is meant.
            letters.replace(letter, letter.asDraft(replaces: const []));
            failed++;
          } else {
            letters.refuse(letter.id);
          }
        }
      }
    } finally {
      letters.sending = null;
    }
    return (sent, failed);
  }

  /// As the server holds messages that are overdue.
  static const _tooLate = Duration(hours: 1);

  Future<void> _uploadDraft(Letter letter) async {
    if (letter.draftId case final id?) {
      try {
        await _sendNow(
          'PUT',
          _draftPath(id),
          body: {...letter.content, 'revision': letter.revision ?? 0},
        );
        return;
      } on NotFoundException {
        // Deleted or sent elsewhere: keep the text as a new one.
      } on ConflictException {
        // Changed elsewhere meanwhile: keep both.
      }
    }
    await _sendNow('POST', '/drafts', body: letter.content);
  }

  /// The draft a sent letter came from, unless it was changed since.
  Future<void> _dropDraft(Letter letter) async {
    final id = letter.draftId;
    if (id == null) return;
    try {
      final d = asJson(_decode(await _sendNow('GET', _draftPath(id))));
      if (d['revision'] == letter.revision) {
        await _sendNow('DELETE', _draftPath(id));
      }
    } on ApiException {
      // Already gone, or it stays as a draft.
    }
  }

  static Json _timing(int? delaySecs, DateTime? sendAt) => {
    if (sendAt != null) 'send_at': sendAt.toUtc().toIso8601String(),
    if (sendAt == null && delaySecs != null && delaySecs > 0)
      'delay_secs': delaySecs,
  };

  static SendResult _sendResult(Object? j) =>
      j is Map<String, dynamic> ? SendResult.fromJson(j) : const SendResult();

  // ---- Outbox ----

  Future<List<OutboxItem>> outbox() async =>
      (await _list('/outbox')).map(OutboxItem.fromJson).toList();

  /// Takes a queued message back (undo / edit) and returns its content.
  Future<SendRequest> takeFromOutbox(String id) async => SendRequest.fromJson(
    await _obj('DELETE', '/outbox/${Uri.encodeComponent(id)}'),
  );

  Future<void> sendOutboxNow(String id) =>
      _json('POST', '/outbox/${Uri.encodeComponent(id)}/send');

  // ---- Drafts ----

  String _draftPath(String id) => '/drafts/${Uri.encodeComponent(id)}';

  /// Mailmux drafts, newest first; with [asked] only those an assistant
  /// asks to send.
  Future<List<Draft>> listDrafts({int? limit, bool asked = false}) async =>
      (await _list(
        '/drafts',
        query: {'limit': limit?.toString(), if (asked) 'asked': 'true'},
      )).map(Draft.fromJson).toList();

  Future<List<TrashRequest>> trashRequests() async =>
      (await _list('/trash-requests')).map(TrashRequest.fromJson).toList();

  /// Moves what was asked for to Trash. Gives how many messages could not be.
  Future<int> approveTrash(String id) async {
    final j = await _obj('POST', '/trash-requests/${Uri.encodeComponent(id)}');
    return (j['left'] as num?)?.toInt() ?? 0;
  }

  Future<void> declineTrash(String id) =>
      _json('DELETE', '/trash-requests/${Uri.encodeComponent(id)}');

  Future<Draft> getDraft(String id) async =>
      Draft.fromJson(await _obj('GET', _draftPath(id)));

  /// A draft from another mail program, as one to go on with here.
  Future<Draft> draftOfMessage(String messageId) async => Draft.fromJson(
    await _obj('POST', '/messages/${Uri.encodeComponent(messageId)}/draft'),
  );

  /// A message the user sent, as a new draft. With [to], only to those.
  Future<Draft> sendAgain(String messageId, {List<String>? to}) async =>
      Draft.fromJson(
        await _obj(
          'POST',
          '/messages/${Uri.encodeComponent(messageId)}/draft',
          body: {'again': true, 'to': ?to},
        ),
      );

  Future<Draft> createDraft(DraftSave draft) async =>
      Draft.fromJson(await _obj('POST', '/drafts', body: draft.toJson()));

  /// Saves over [revision] (the one this edit started from). Throws
  /// [ConflictException] when another device saved the draft since.
  Future<Draft> updateDraft(String id, int revision, DraftSave draft) async =>
      Draft.fromJson(
        await _obj(
          'PUT',
          _draftPath(id),
          body: draft.toJson(revision: revision),
        ),
      );

  Future<void> deleteDraft(String id) => _json('DELETE', _draftPath(id));

  /// Sends the draft as saved; the server deletes it after a successful send.
  /// With [revision] only if that is still the current one.
  Future<SendResult> sendDraft(
    String id, {
    int? revision,
    int? delaySecs,
    DateTime? sendAt,
    String? clientId,
    List<String> replaces = const [],
  }) async {
    final timing = {
      ..._timing(delaySecs, sendAt),
      ..._once(clientId, replaces),
      'revision': ?revision,
    };
    return _sendResult(
      await _json(
        'POST',
        '${_draftPath(id)}/send',
        body: timing.isEmpty ? null : timing,
      ),
    );
  }

  // ---- Push ----

  /// base64url VAPID public key (`applicationServerKey`).
  Future<String> pushVapidKey() async =>
      jString(await _obj('GET', '/push/vapid-key'), 'public_key');

  Future<List<PushDevice>> pushSubscriptions() async =>
      (await _list('/push/subscriptions')).map(PushDevice.fromJson).toList();

  Future<PushDevice> subscribePush(PushSubscriptionRequest req) async =>
      PushDevice.fromJson(
        await _obj('POST', '/push/subscriptions', body: req.toJson()),
      );

  /// This phone keeps a connection of its own, to [pushListenUrl].
  Future<void> subscribePushApp(String deviceName) =>
      _json('POST', '/push/app', body: {'device_name': deviceName});

  Future<void> unsubscribePushApp() => _json('DELETE', '/push/app');

  Uri get pushListenUrl => uri('/push/listen');

  Future<void> deletePushSubscription(String id) =>
      _json('DELETE', '/push/subscriptions/${Uri.encodeComponent(id)}');

  /// Removes this device's subscription when only its endpoint is known.
  Future<void> unsubscribePush(String endpoint) =>
      _json('POST', '/push/unsubscribe', body: {'endpoint': endpoint});

  /// The user's own log, newest first, from before the entry [before].
  /// [kind]: `security`, `assistants` or null for everything.
  Future<List<ActivityEntry>> activity({String? kind, int? before}) async {
    final l = await _list(
      '/activity',
      query: {'kind': kind, 'before': before?.toString()},
    );
    return [for (final x in l) ActivityEntry.fromJson(x)];
  }

  /// Null until they are set.
  Future<QuietHours?> quietHours() async {
    final j = await _json('GET', '/push/quiet');
    return j is Json ? QuietHours.fromJson(j) : null;
  }

  Future<void> setQuietHours(QuietHours q) =>
      _json('PUT', '/push/quiet', body: q.toJson());

  /// Accounts and single addresses whose mail does not notify.
  Future<({Set<String> accounts, Set<GroupAddress> addresses})>
  quietAccounts() async {
    final j = await _obj('GET', '/push/accounts');
    return (
      accounts: {...(j['account_ids'] as List).cast<String>()},
      addresses: {
        for (final a in (j['addresses'] as List).cast<Json>())
          (accountId: jString(a, 'account_id'), address: jString(a, 'address')),
      },
    );
  }

  Future<void> setQuietAccounts(
    ({Set<String> accounts, Set<GroupAddress> addresses}) quiet,
  ) => _json(
    'PUT',
    '/push/accounts',
    body: {
      'account_ids': [...quiet.accounts],
      'addresses': [
        for (final a in quiet.addresses)
          {'account_id': a.accountId, 'address': a.address},
      ],
    },
  );

  Future<PushTestResult> testPush() async =>
      PushTestResult.fromJson(await _obj('POST', '/push/test'));

  /// `GET /readyz` lives outside `/api/v1`.
  Future<bool> ready() async {
    try {
      final res = await _client
          .get(server.replace(path: '${server.path}/readyz'))
          .timeout(const Duration(seconds: 5));
      return res.statusCode == 200;
    } catch (_) {
      return false;
    }
  }
}

/// Copies of a message's files for a forward, and the names of those left
/// out for size and for a virus.
typedef ForwardFiles = ({
  List<Attachment> attachments,
  List<String> skipped,
  List<String> infected,
});
