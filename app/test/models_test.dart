import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/core/api/models.dart';

import 'helpers/fakes.dart';

void main() {
  test('Me parses role and totp', () {
    final me = Me.fromJson(meJson(totp: true));
    expect(me.isAdmin, isTrue);
    expect(me.totpEnabled, isTrue);
    expect(Me.fromJson({'role': 'user'}).isAdmin, isFalse);
  });

  test('Account parses status, progress and tolerates nulls', () {
    final a = Account.fromJson({
      ...accountJson(),
      'status': 'needs_reauth',
      'import_done': false,
      'import_progress': {'done': 10, 'total': null},
      'last_sync_at': null,
      'color': '#ff0000',
    });
    expect(a.status, AccountStatus.needsReauth);
    expect(a.importProgress.done, 10);
    expect(a.importProgress.fraction, isNull);
    expect(a.lastSyncAt, isNull);
    expect(a.colorValue, 0xFFFF0000);
    // Empty import_progress ({} from a fresh account) and unknown status.
    final b = Account.fromJson({
      ...accountJson(),
      'import_progress': {},
      'status': 'weird',
      'color': null,
    });
    expect(b.importProgress.done, 0);
    expect(b.status, AccountStatus.unknown);
    expect(b.colorValue, colorForId(accountId));
  });

  test('ThreadSummary keeps the raw paging cursor and handles null date', () {
    final t = ThreadSummary.fromJson(
      threadJson('t1', 'Hello', unread: 2, date: '2026-12-18T09:00:00.123456Z'),
    );
    expect(t.unread, isTrue);
    expect(t.lastDateRaw, '2026-12-18T09:00:00.123456Z');
    expect(t.participants, ['Alice Rossi', 'Bob']);
    final n = ThreadSummary.fromJson({
      ...threadJson('t2', ''),
      'last_date': null,
    });
    expect(n.lastDate, isNull);
    expect(n.lastDateRaw, isNull);
  });

  test('MessageBody flattens MessageRow and parses attachments', () {
    final b = MessageBody.fromJson({
      'id': 'm1',
      'account_id': accountId,
      'thread_id': null,
      'message_id_hdr': null,
      'subject': 'S',
      'from_addr': 'a@b.c',
      'from_name': '',
      'to_addrs': ['me@example.com'],
      'cc_addrs': [],
      'date': null,
      'snippet': '',
      'has_attachments': true,
      'attachment_names': ['x.pdf'],
      'is_seen': false,
      'is_flagged': true,
      'is_answered': false,
      'is_draft': false,
      'mailboxes': ['inbox:INBOX'],
      'text': 'hello',
      'html': null,
      'attachments': [
        {
          'filename': null,
          'content_type': 'application/pdf',
          'size': 42,
          'content_id': null,
          'is_inline': false,
          'part_index': 3,
        },
      ],
      'list_unsubscribe': {
        'uris': ['mailto:u@x'],
        'one_click': true,
      },
      'has_calendar': false,
      'remote_content_blocked': true,
    });
    expect(b.row.fromLabel, 'a@b.c');
    expect(b.row.isFlagged, isTrue);
    expect(b.html, isNull);
    expect(b.attachments.single.partIndex, 3);
    expect(b.attachments.single.filename, isNull);
    expect(b.listUnsubscribe!.oneClick, isTrue);
    expect(b.remoteContentBlocked, isTrue);
  });

  test('ImapConfig serialises to the documented shape', () {
    const c = ImapConfig(
      host: 'imap.x',
      port: 993,
      security: Security.tls,
      username: 'u',
      password: 'p',
      smtp: SmtpSettings(
        host: 'smtp.x',
        port: 587,
        security: Security.starttls,
      ),
    );
    final j = c.copyWith(pinnedFingerprint: 'ab').toJson();
    expect(j['auth'], {'method': 'password', 'password': 'p'});
    expect(j['smtp'], {'host': 'smtp.x', 'port': 587, 'security': 'starttls'});
    expect(j['pinned_fingerprint'], 'ab');
  });

  test('ServerEvent parses every SSE type', () {
    expect(
      ServerEvent.fromJson({'type': 'changed', 'seq_hint': null}),
      isA<ChangedEvent>(),
    );
    final s = ServerEvent.fromJson({
      'type': 'account_status',
      'account_id': 'a',
      'status': 'degraded',
    }) as AccountStatusEvent;
    expect(s.status, AccountStatus.degraded);
    final p = ServerEvent.fromJson({
      'type': 'import_progress',
      'account_id': 'a',
      'done': 3,
      'total': null,
    }) as ImportProgressEvent;
    expect(p.progress.done, 3);
    expect(
      ServerEvent.fromJson({'type': 'server_going_down'}),
      isA<ServerGoingDownEvent>(),
    );
    final o = ServerEvent.fromJson({
      'type': 'outbox_status',
      'outbox_id': 'q1',
      'status': 'failed',
      'error': 'smtp down',
    }) as OutboxStatusEvent;
    expect((o.outboxId, o.status, o.error), ('q1', 'failed', 'smtp down'));
    expect(ServerEvent.fromJson({'type': 'future_thing'}), isNull);
  });

  test('SendRequest omits optional fields', () {
    const r = SendRequest(
      accountId: 'a',
      to: ['x@y.z'],
      subject: 's',
      text: 't',
    );
    expect(r.toJson().containsKey('in_reply_to_message'), isFalse);
    expect(r.toJson().containsKey('html'), isFalse);
  });

  test('Draft round-trips JSON and tolerates nulls', () {
    final j = draftJson(
      'd1',
      revision: 7,
      to: ['a@x.org'],
      subject: 'S',
      text: 'T',
      inReplyTo: 'm1',
    );
    final d = Draft.fromJson(j);
    expect(d.id, 'd1');
    expect(d.revision, 7);
    expect(d.accountId, accountId);
    expect(d.to, ['a@x.org']);
    expect(d.inReplyToMessage, 'm1');
    expect(d.html, isNull);
    expect(d.updatedAt, DateTime.utc(2026, 12, 18, 9, 30));
    final back = d.toJson();
    expect(back['id'], 'd1');
    expect(back['revision'], 7);
    expect(back['to'], ['a@x.org']);
    expect(back['in_reply_to_message'], 'm1');
    expect(Draft.fromJson(back).updatedAt, d.updatedAt);

    final empty = Draft.fromJson({'id': 'd2', 'account_id': null});
    expect(empty.accountId, isNull);
    expect(empty.revision, 0);
    expect(empty.to, isEmpty);
    expect(empty.subject, '');
  });

  test('DraftSave includes revision only when given', () {
    const s = DraftSave(accountId: 'a', subject: 'S');
    expect(s.toJson().containsKey('revision'), isFalse);
    expect(s.toJson(revision: 3)['revision'], 3);
    expect(s.toJson()['account_id'], 'a');
    expect(s.toJson()['cc'], isEmpty);
  });
}
