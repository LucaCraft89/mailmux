import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/api/api_client.dart';
import 'package:mailmux/core/api/api_error.dart';
import 'package:mailmux/core/api/models.dart';

import 'helpers/fakes.dart';

void main() {
  late List<http.Request> reqs;
  MailmuxApi api(Handler h, {String? token = 'tok'}) {
    reqs = [];
    return MailmuxApi(
      server: Uri.parse('https://mail.example.com'),
      token: token,
      client: RecordingClient(h, reqs),
    );
  }

  test('normaliseServerUrl', () {
    expect(
      normaliseServerUrl('mail.example.com/').toString(),
      'https://mail.example.com',
    );
    expect(
      normaliseServerUrl('http://127.0.0.1:8098').toString(),
      'http://127.0.0.1:8098',
    );
    expect(
      normaliseServerUrl('https://x.org/mailmux/').toString(),
      'https://x.org/mailmux',
    );
    expect(() => normaliseServerUrl('  '), throwsFormatException);
    expect(() => normaliseServerUrl('ftp://x'), throwsFormatException);
  });

  test('login sends device name and parses the result', () async {
    final a = api(
      (req) => jsonResponse({
        'token': 't',
        'expires_at': '2027-01-01T00:00:00Z',
        'user': meJson(),
      }),
      token: null,
    );
    final r = await a.login(
      email: 'me@example.com',
      password: 'pw',
      deviceName: 'test',
    );
    expect(r.token, 't');
    expect(reqs.single.url.path, '/api/v1/auth/login');
    expect(reqs.single.headers.containsKey('Authorization'), isFalse);
    final body = jsonDecode(reqs.single.body) as Map<String, dynamic>;
    expect(body, {
      'email': 'me@example.com',
      'password': 'pw',
      'device_name': 'test',
    });
  });

  test('typed errors', () async {
    Future<Object> err(int status, String msg) async {
      try {
        await api((_) => jsonResponse({'error': msg}, status)).me();
      } catch (e) {
        return e;
      }
      fail('no error');
    }

    expect(await err(400, 'totp_required'), isA<TotpRequiredException>());
    expect(await err(400, 'invalid email'), isA<BadRequestException>());
    expect(await err(401, 'unauthorized'), isA<UnauthorizedException>());
    expect(await err(404, 'not found'), isA<NotFoundException>());
    expect(await err(429, 'slow down'), isA<RateLimitedException>());
    expect(await err(502, 'bad password'), isA<UpstreamException>());
    expect(await err(500, 'internal error'), isA<ServerException>());
    final cert = await err(
      409,
      'untrusted_certificate:aabbcc',
    ) as UntrustedCertificateException;
    expect(cert.fingerprint, 'aabbcc');
    expect(cert.displayFingerprint, 'AA:BB:CC');
  });

  test('network failures become NetworkException', () async {
    final a = api((_) => throw http.ClientException('refused'));
    expect(a.me(), throwsA(isA<NetworkException>()));
  });

  test('threads passes role, account and the raw before cursor', () async {
    final a = api((_) => jsonResponse([threadJson('t1', 'Hi')]));
    final list = await a.threads(
      role: 'inbox',
      account: accountId,
      before: '2026-12-18T09:00:00.123456Z',
      limit: 50,
    );
    expect(list.single.subject, 'Hi');
    final q = reqs.single.url.queryParameters;
    expect(q['role'], 'inbox');
    expect(q['account'], accountId);
    expect(q['before'], '2026-12-18T09:00:00.123456Z');
    expect(q['limit'], '50');
    expect(reqs.single.headers['Authorization'], 'Bearer tok');
  });

  test('search passes q verbatim and returns highlight terms', () async {
    final a = api(
      (_) => jsonResponse({
        'threads': [threadJson('t1', 'Report')],
        'highlight': ['report'],
      }),
    );
    final r = await a.search('from:alice "quarterly report" -is:unread');
    expect(
      reqs.single.url.queryParameters['q'],
      'from:alice "quarterly report" -is:unread',
    );
    expect(r.highlight, ['report']);
  });

  test('search pages with before and before_id', () async {
    final a = api((_) => jsonResponse({'threads': [], 'highlight': []}));
    await a.search(
      'x',
      before: '2026-12-18T09:00:00Z',
      beforeId: 't9',
      limit: 50,
    );
    final q = reqs.single.url.queryParameters;
    expect(q['before'], '2026-12-18T09:00:00Z');
    expect(q['before_id'], 't9');
    expect(q['limit'], '50');
  });

  test('send posts SendRequest', () async {
    final a = api((_) => jsonResponse({'ok': true}));
    await a.send(
      const SendRequest(
        accountId: 'a',
        to: ['x@y.z'],
        subject: 'Re: s',
        text: 'body',
        inReplyToMessage: 'm1',
      ),
    );
    final b = jsonDecode(reqs.single.body) as Map<String, dynamic>;
    expect(reqs.single.method, 'POST');
    expect(reqs.single.url.path, '/api/v1/send');
    expect(b['in_reply_to_message'], 'm1');
    expect(b['cc'], isEmpty);
  });

  test('flags only sends given fields', () async {
    final a = api((_) => jsonResponse({'ok': true}));
    await a.setFlags('m1', seen: true);
    expect(jsonDecode(reqs.single.body), {'seen': true});
  });

  test('google status is false on 404 (older server)', () async {
    expect(
      await api((_) => jsonResponse({'error': 'not found'}, 404))
          .oauthConfigured(OAuthIdp.google),
      isFalse,
    );
    expect(
      await api((_) => jsonResponse({'configured': true}))
          .oauthConfigured(OAuthIdp.microsoft),
      isTrue,
    );
    expect(reqs.last.url.path, '/api/v1/oauth/microsoft/status');
  });

  test('admin OAuth put sends tenant only when given', () async {
    final a = api((_) => jsonResponse({'ok': true}));
    await a.adminSetOAuth(
      OAuthIdp.microsoft,
      clientId: 'c',
      clientSecret: 's',
      tenant: 'consumers',
    );
    await a.adminSetOAuth(OAuthIdp.google, clientId: 'g', clientSecret: 's');
    expect(reqs[0].url.path, '/api/v1/admin/oauth/microsoft');
    expect(jsonDecode(reqs[0].body)['tenant'], 'consumers');
    expect((jsonDecode(reqs[1].body) as Map).containsKey('tenant'), isFalse);
  });

  test('events URI carries the token in the query', () {
    final a = api((_) => jsonResponse({}));
    expect(
      a.eventsUri().toString(),
      'https://mail.example.com/api/v1/events?access_token=tok',
    );
  });
}
