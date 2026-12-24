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
    await a.setFlags('m1', thread: 't1', seen: true);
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

  group('drafts', () {
    test('list, get and delete use the documented paths', () async {
      final a = api((req) {
        if (req.method == 'DELETE') return jsonResponse({'ok': true});
        if (req.url.path == '/api/v1/drafts') {
          return jsonResponse([draftJson('d1', subject: 'Hi')]);
        }
        return jsonResponse(draftJson('d1', revision: 4));
      });
      final list = await a.listDrafts(limit: 20);
      expect(list.single.subject, 'Hi');
      expect(reqs.last.url.queryParameters['limit'], '20');
      expect((await a.getDraft('d1')).revision, 4);
      expect(reqs.last.url.path, '/api/v1/drafts/d1');
      await a.deleteDraft('d1');
      expect(reqs.last.method, 'DELETE');
      expect(reqs.last.url.path, '/api/v1/drafts/d1');
    });

    test('create posts DraftSave without revision', () async {
      final a = api((_) => jsonResponse(draftJson('d1')));
      final d = await a.createDraft(
        const DraftSave(
          accountId: accountId,
          to: ['bob@example.org'],
          subject: 'S',
          text: 'T',
          inReplyToMessage: 'm1',
        ),
      );
      expect(d.id, 'd1');
      expect(reqs.single.method, 'POST');
      expect(reqs.single.url.path, '/api/v1/drafts');
      final b = jsonDecode(reqs.single.body) as Map<String, dynamic>;
      expect(b.containsKey('revision'), isFalse);
      expect(b['account_id'], accountId);
      expect(b['to'], ['bob@example.org']);
      expect(b['in_reply_to_message'], 'm1');
    });

    test('update puts the revision it started from', () async {
      final a = api((_) => jsonResponse(draftJson('d1', revision: 3)));
      final d = await a.updateDraft('d1', 2, const DraftSave(text: 'x'));
      expect(d.revision, 3);
      expect(reqs.single.method, 'PUT');
      expect(reqs.single.url.path, '/api/v1/drafts/d1');
      final b = jsonDecode(reqs.single.body) as Map<String, dynamic>;
      expect(b['revision'], 2);
      expect(b['text'], 'x');
    });

    test('409 on update is a ConflictException', () async {
      final a = api(
        (_) => jsonResponse({'error': 'draft is at revision 5'}, 409),
      );
      expect(
        a.updateDraft('d1', 2, const DraftSave()),
        throwsA(
          isA<ConflictException>().having(
            (e) => e.message,
            'message',
            'draft is at revision 5',
          ),
        ),
      );
    });

    test('send posts to /drafts/{id}/send', () async {
      final a = api((_) => jsonResponse({'ok': true}));
      await a.sendDraft('d1');
      expect(reqs.single.method, 'POST');
      expect(reqs.single.url.path, '/api/v1/drafts/d1/send');
    });
  });

  group('push', () {
    test('vapid key and test result', () async {
      final a = api(
        (req) => req.url.path.endsWith('vapid-key')
            ? jsonResponse({'public_key': 'BPub'})
            : jsonResponse({'delivered': 2, 'failed': 1}),
      );
      expect(await a.pushVapidKey(), 'BPub');
      final r = await a.testPush();
      expect(reqs.last.method, 'POST');
      expect(reqs.last.url.path, '/api/v1/push/test');
      expect((r.delivered, r.failed), (2, 1));
    });

    test('subscribe posts kind, endpoint, keys and device name', () async {
      final a = api(
        (_) => jsonResponse({
          'id': 's1',
          'kind': 'webpush',
          'device_name': 'Chrome on Windows',
          'created_at': '2026-12-18T09:00:00Z',
          'last_success_at': null,
          'failures': 0,
        }),
      );
      final d = await a.subscribePush(
        const PushSubscriptionRequest(
          kind: PushKind.webpush,
          endpoint: 'https://push.example.com/abc',
          p256dh: 'BKey',
          auth: 'secret',
          deviceName: 'Chrome on Windows',
        ),
      );
      expect(d.id, 's1');
      expect(d.kind, PushKind.webpush);
      expect(reqs.single.method, 'POST');
      expect(reqs.single.url.path, '/api/v1/push/subscriptions');
      expect(jsonDecode(reqs.single.body), {
        'kind': 'webpush',
        'endpoint': 'https://push.example.com/abc',
        'keys': {'p256dh': 'BKey', 'auth': 'secret'},
        'device_name': 'Chrome on Windows',
      });
    });

    test('unifiedpush kind is sent as such', () {
      expect(
        const PushSubscriptionRequest(
          kind: PushKind.unifiedpush,
          endpoint: 'https://ntfy.example.com/up1',
          p256dh: 'k',
          auth: 'a',
          deviceName: 'Mailmux on Android',
        ).toJson()['kind'],
        'unifiedpush',
      );
    });

    test('list, delete and unsubscribe', () async {
      final a = api((req) {
        if (req.method == 'GET') {
          return jsonResponse([
            {
              'id': 's1',
              'kind': 'unifiedpush',
              'device_name': 'Pixel',
              'created_at': '2026-12-18T09:00:00Z',
              'last_success_at': '2026-12-18T10:00:00Z',
              'failures': 2,
            },
          ]);
        }
        return jsonResponse({'ok': true});
      });
      final list = await a.pushSubscriptions();
      expect(list.single.kind, PushKind.unifiedpush);
      expect(list.single.failures, 2);
      expect(list.single.lastSuccessAt, DateTime.utc(2026, 12, 18, 10));
      await a.deletePushSubscription('s1');
      expect(reqs.last.method, 'DELETE');
      expect(reqs.last.url.path, '/api/v1/push/subscriptions/s1');
      await a.unsubscribePush('https://push.example.com/abc');
      expect(reqs.last.url.path, '/api/v1/push/unsubscribe');
      expect(jsonDecode(reqs.last.body), {
        'endpoint': 'https://push.example.com/abc',
      });
    });
  });
}
