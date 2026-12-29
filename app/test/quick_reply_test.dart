import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/api/api_client.dart';
import 'package:mailmux/core/push/mail_notices.dart';
import 'package:mailmux/features/compose/quick_reply.dart';
import 'package:mailmux/l10n/gen/app_localizations_en.dart';

import 'helpers/fakes.dart';

void main() {
  test('who takes answers', () {
    for (final a in [
      'nia@friends.example',
      'nora@reply.example',
      'reply@forum.example',
      'nonna.rispondi@family.example',
    ]) {
      expect(takesReplies(a), isTrue, reason: a);
    }
    for (final a in [
      'noreply@shop.example',
      'No-Reply@shop.example',
      'orders-noreply@shop.example',
      'no_reply+x1@shop.example',
      'donotreply@bank.example',
      'non-rispondere@posta.example',
      '',
    ]) {
      expect(takesReplies(a), isFalse, reason: a);
    }
  });

  test('an answer without the composer is what the composer sends', () async {
    MailNotices.retry = Duration.zero;
    final sent = <Map<String, dynamic>>[];
    var lost = 1;
    final api = MailmuxApi(
      server: Uri.parse('https://mail.example.com'),
      token: 'tok',
      client: RecordingClient((req) {
        switch (req.url.path) {
          case '/api/v1/threads/t1':
            return jsonResponse([
              {
                'id': 'm1',
                'account_id': accountId,
                'thread_id': 't1',
                'subject': 'Keys',
                'from_addr': 'marco@friends.example',
                'from_name': 'Marco',
                'to_addrs': ['Shop <shop@x.example>', 'ines@friends.example'],
                'date': '2026-12-29T07:19:00Z',
              },
            ]);
          case '/api/v1/messages/m1':
            return jsonResponse({'id': 'm1', 'text': 'Who has them?'});
          case '/api/v1/accounts':
            return jsonResponse([
              {
                ...accountJson(),
                'aliases': ['shop@x.example'],
              },
            ]);
          case '/api/v1/auth/me':
            return jsonResponse(meJson());
          case '/api/v1/prefs':
            return jsonResponse({
              'revision': 1,
              'doc': {
                'sending': {'undo_secs': 20},
                'signatures': {
                  accountId: {'text': 'Long', 'reply': 'Luca {email}'},
                },
              },
            });
          case '/api/v1/send':
            sent.add(jsonDecode(req.body) as Map<String, dynamic>);
            // The first answer gets lost.
            if (lost-- > 0) throw http.ClientException('gone');
            return jsonResponse({'outbox_id': 'o1'});
        }
        return jsonResponse({'error': 'not found'}, 404);
      }, []),
    );
    await sendQuickReply(
      api,
      threadId: 't1',
      messageId: 'm1',
      text: 'I do <3',
      clientId: 'c1',
      l: AppLocalizationsEn(),
      get: MailNotices.awake,
    );
    expect(sent, hasLength(2));
    expect(sent.first['client_id'], 'c1');
    final s = sent.last;
    expect(s['client_id'], 'c1');
    expect(s['from'], 'shop@x.example');
    expect(s['to'], ['marco@friends.example']);
    expect(s['cc'], isEmpty);
    expect(s['subject'], 'Re: Keys');
    expect(s['in_reply_to_message'], 'm1');
    expect(s['delay_secs'], 20);
    expect(
      s['source'],
      matches(
        RegExp(
          r'^I do \\<3\n\nLuca shop@x\.example\n\nOn Dec 29, 2026.*, Marco wrote:\n> Who has them\?\n$',
        ),
      ),
    );
    expect(s['html'], contains('I do &lt;3'));
  });
}
