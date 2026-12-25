import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/core/push/push_messages.dart';
import 'package:mailmux/l10n/gen/app_localizations.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  final en = PushStrings.english;

  test('new_mail: count, plural and a collapsing tag', () {
    final one = noticeForPayload({'type': 'new_mail', 'count': 1}, en)!;
    expect(one.title, 'Mailmux');
    expect(one.body, '1 new message');
    expect(one.tag, 'mailmux-new-mail');
    expect(one.renotify, isTrue);
    expect(
      noticeForPayload({'type': 'new_mail', 'count': 5}, en)!.body,
      '5 new messages',
    );
    // Missing or bad count still says something sensible.
    expect(noticeForPayload({'type': 'new_mail'}, en)!.body, '1 new message');
  });

  test('reauth and test payloads', () {
    expect(
      noticeForPayload({
        'type': 'account_needs_reauth',
        'account_id': 'a',
      }, en)!.body,
      'An account needs to be reconnected',
    );
    final t = noticeForPayload({'type': 'test'}, en)!;
    expect(t.body, 'Notifications are working');
    expect(t.renotify, isFalse);
  });

  test('unknown or malformed payloads give nothing', () {
    expect(noticeForPayload({'type': 'other'}, en), isNull);
    expect(noticeForPayload('new_mail', en), isNull);
    expect(noticeForBytes(utf8.encode('not json'), en), isNull);
    expect(
      noticeForBytes(utf8.encode('{"type":"new_mail","count":3}'), en)!.body,
      '3 new messages',
    );
  });

  test('localised strings (Android) come from l10n', () {
    final it = lookupAppLocalizations(const Locale('it'));
    final s = PushStrings(
      title: 'Mailmux',
      newMessages: it.pushNewMessages,
      needsReauth: it.pushNeedsReauth,
      test: it.pushTestBody,
      snoozeEnded: it.pushSnoozeEnded,
      noAnswer: it.pushNoAnswer,
      approvalNeeded: it.pushApprovalNeeded,
      digestReady: it.digestReady,
      notSent: it.pushNotSent,
      diskLow: it.pushDiskLow,
      diskFull: it.pushDiskFull,
      newLogin: it.pushNewLogin,
    );
    expect(
      noticeForPayload({'type': 'new_mail', 'count': 2}, s)!.body,
      '2 nuovi messaggi',
    );
    expect(
      noticeForPayload({'type': 'new_mail', 'count': 1}, s)!.body,
      '1 nuovo messaggio',
    );
    final enL = lookupAppLocalizations(const Locale('en'));
    for (final n in [1, 2, 7]) {
      expect(enL.pushNewMessages(n), en.newMessages(n));
    }
    expect(enL.pushNeedsReauth, en.needsReauth);
    expect(enL.pushTestBody, en.test);
    expect(enL.pushApprovalNeeded, en.approvalNeeded);
    expect(enL.digestReady, en.digestReady);
    expect(enL.pushNotSent, en.notSent);
    expect(enL.pushNoAnswer(1), en.noAnswer(1));
    expect(enL.pushNoAnswer(3), en.noAnswer(3));
    expect(noticeForPayload({'type': 'not_sent'}, s)!.body, it.pushNotSent);
    expect(enL.pushDiskLow, en.diskLow);
    expect(enL.pushDiskFull, en.diskFull);
    expect(enL.pushNewLogin, en.newLogin);
    expect(noticeForPayload({'type': 'new_login'}, s)!.body, s.newLogin);
    expect(
      noticeForPayload({'type': 'disk_space', 'full': true}, s)!.body,
      it.pushDiskFull,
    );
    expect(noticeForPayload({'type': 'digest_ready'}, s)!.body, it.digestReady);
    expect(
      noticeForPayload({'type': 'approval_needed'}, s)!.body,
      it.pushApprovalNeeded,
    );
  });

  test('describeUserAgent', () {
    expect(
      describeUserAgent(
        'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 '
        '(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36',
      ),
      'Chrome on Windows',
    );
    expect(
      describeUserAgent(
        'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 '
        '(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0',
      ),
      'Edge on Windows',
    );
    expect(
      describeUserAgent(
        'Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 '
        'Firefox/133.0',
      ),
      'Firefox on Linux',
    );
    expect(
      describeUserAgent(
        'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 '
        '(KHTML, like Gecko) Version/18.1 Safari/605.1.15',
      ),
      'Safari on macOS',
    );
    expect(
      describeUserAgent(
        'Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 '
        '(KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36',
      ),
      'Chrome on Android',
    );
    expect(describeUserAgent('curl/8'), 'Browser');
  });

  test('base64url helpers', () {
    final bytes = [0xfb, 0xff, 0x01, 0x02];
    final s = base64UrlNoPad(bytes);
    expect(s.contains('='), isFalse);
    expect(s.contains('+') || s.contains('/'), isFalse);
    expect(base64UrlDecodeLoose(s), bytes);
    expect(base64UrlDecodeLoose('$s=='), bytes);
  });
}
