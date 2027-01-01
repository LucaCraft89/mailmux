import 'package:flutter_test/flutter_test.dart';
import 'package:intl/date_symbol_data_local.dart';
import 'package:mailmux/core/files/file_saver.dart';
import 'package:mailmux/core/sse/sse_client.dart';
import 'package:mailmux/core/util/dates.dart';
import 'package:mailmux/core/util/emails.dart';
import 'package:mailmux/core/util/highlight.dart';
import 'package:mailmux/features/compose/compose_draft.dart';
import 'package:mailmux/features/compose/outgoing.dart';
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/features/theme/theme_settings.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  setUpAll(() => initializeDateFormatting('en'));

  group('SseParser', () {
    test('parses split chunks, comments and multi-line data', () {
      final p = SseParser();
      final out = <SseFrame>[
        ...p.add(': keep-alive\n\ndata: {"type":'),
        ...p.add('"changed"}\n\n'),
        ...p.add('event: x\r\ndata: a\r\ndata: b\r\n\r\n'),
      ];
      expect(out[0], isA<SseHeartbeat>());
      expect((out[1] as SseMessage).data, '{"type":"changed"}');
      final m = out[2] as SseMessage;
      expect(m.event, 'x');
      expect(m.data, 'a\nb');
    });
  });

  test('email validation', () {
    expect(isValidEmail('a@b.co'), isTrue);
    expect(isValidEmail('Alice Rossi <alice@example.org>'), isTrue);
    expect(isValidEmail('alice@'), isFalse);
    expect(isValidEmail('no spaces@x.com'), isFalse);
    expect(bareAddress('Bob <BOB@X.org>'), 'bob@x.org');
    expect(splitAddresses('a@b.c, d@e.f;g@h.i'), ['a@b.c', 'd@e.f', 'g@h.i']);
    expect(
      splitAddresses(
        '"Rossi, Mario" <m@b.c>, Bianchi, Anna <a@b.c>; x@b.c\nfoo, bar',
      ),
      [
        '"Rossi, Mario" <m@b.c>',
        'Bianchi, Anna <a@b.c>',
        'x@b.c',
        'foo',
        'bar',
      ],
    );
    expect(splitAddresses('"Rossi, <m@b.c>,, '), ['"Rossi', '<m@b.c>']);
  });

  test('relative dates', () {
    final now = DateTime(2026, 12, 18, 15);
    expect(
      formatRelativeDate(DateTime(2026, 12, 18, 9, 5), locale: 'en', now: now),
      '09:05',
    );
    expect(
      formatRelativeDate(DateTime(2026, 3, 2), locale: 'en', now: now),
      'Mar 2',
    );
    expect(
      formatRelativeDate(DateTime(2025, 3, 2), locale: 'en', now: now),
      '3/2/2025',
    );
    expect(formatRelativeDate(null, locale: 'en'), '');
  });

  test('highlight spans', () {
    final spans = highlightSpans('Quarterly REPORT draft', [
      'report',
    ], const TextStyle(fontWeight: FontWeight.bold));
    expect(spans.map((s) => s.text), ['Quarterly ', 'REPORT', ' draft']);
    expect(spans[1].style?.fontWeight, FontWeight.bold);
  });

  test('safe filenames', () {
    expect(safeFilename('../../etc/passwd'), '.._.._etc_passwd');
    expect(safeFilename(''), 'attachment');
  });

  group('ComposeDraft.forward', () {
    final msg = MessageRow.fromJson({
      'id': 'm1',
      'account_id': 'acc',
      'subject': 'Plans',
      'from_addr': 'alice@x.org',
      'from_name': 'Alice',
      'to_addrs': ['me@example.com'],
    });
    const header = ['-- Forwarded --', 'From: Alice <alice@x.org>'];
    const file = Attachment(
      uploadId: 'u1',
      filename: 'f.pdf',
      contentType: 'application/pdf',
      size: 4,
    );

    test('inline forward keeps the text under the header', () {
      final d = ComposeDraft.forward(
        msg: msg,
        header: header,
        bodyText: 'hi\nthere\n',
        attachments: const [file],
        format: BodyFormat.plain,
      );
      expect(d.to, isEmpty);
      expect(d.subject, 'Fwd: Plans');
      expect(
        d.body,
        '\n\n-- Forwarded --\nFrom: Alice <alice@x.org>\n\nhi\nthere\n',
      );
      expect(d.attachments.single.uploadId, 'u1');
      expect(d.inReplyToMessage, 'm1');
      expect(d.accountId, 'acc');
    });

    test('markdown keeps header lines apart; HTML escapes', () {
      final md = ComposeDraft.forward(
        msg: msg,
        header: header,
        bodyText: 'x',
        attachments: const [],
      );
      expect(md.body, contains('-- Forwarded --  \nFrom:'));
      final html = ComposeDraft.forward(
        msg: msg,
        header: header,
        bodyText: '<b>A & B</b>',
        attachments: const [],
        format: BodyFormat.html,
      );
      expect(html.body, contains('From: Alice &lt;alice@x.org&gt;'));
      expect(html.body, contains('&lt;b&gt;A &amp; B&lt;/b&gt;'));
    });

    test('as attachment starts empty; Fwd: is not repeated', () {
      final d = ComposeDraft.forward(
        msg: MessageRow.fromJson({
          'id': 'm1',
          'account_id': 'acc',
          'subject': 'FW: Plans',
        }),
        header: header,
        bodyText: 'ignored',
        attachments: const [file],
        asAttachment: true,
      );
      expect(d.body, isEmpty);
      expect(d.subject, 'FW: Plans');
    });
  });

  group('ComposeDraft.reply', () {
    MessageRow row({
      String from = 'alice@x.org',
      List<String> to = const ['me@example.com', 'bob@x.org'],
      List<String> cc = const ['carol@x.org'],
    }) => MessageRow.fromJson({
      'id': 'm1',
      'account_id': 'acc',
      'subject': 'Plans',
      'from_addr': from,
      'from_name': 'Alice',
      'to_addrs': to,
      'cc_addrs': cc,
    });

    test('reply goes to the sender only', () {
      final d = ComposeDraft.reply(
        msg: row(),
        bodyText: 'hi\nthere',
        all: false,
        ownAddresses: {'me@example.com'},
        attribution: 'On X, Alice wrote:',
      );
      expect(d.to, ['alice@x.org']);
      expect(d.cc, isEmpty);
      expect(d.subject, 'Re: Plans');
      expect(d.body, contains('> hi\n> there'));
      expect(d.inReplyToMessage, 'm1');
      expect(d.accountId, 'acc');
    });

    test('an HTML reply quotes the original escaped', () {
      final d = ComposeDraft.reply(
        msg: row(),
        bodyText: '<script>x</script>\nA & B',
        all: false,
        ownAddresses: {'me@example.com'},
        attribution: 'On X, <Alice> wrote:',
        format: BodyFormat.html,
      );
      expect(d.format, BodyFormat.html);
      expect(d.body, isNot(contains('<script>')));
      expect(d.body, contains('&lt;script&gt;x&lt;/script&gt;<br>\nA &amp; B'));
      expect(d.body, contains('<p>On X, &lt;Alice&gt; wrote:</p>'));
      expect(d.body, contains('<blockquote>'));
    });

    test('reply-all excludes own addresses', () {
      final d = ComposeDraft.reply(
        msg: row(),
        bodyText: '',
        all: true,
        ownAddresses: {'ME@example.com'},
        attribution: '',
      );
      expect(d.to, ['alice@x.org']);
      expect(d.cc, ['bob@x.org', 'carol@x.org']);
    });

    test('the answer goes where the sender wants it', () {
      List<List<String>> reply(
        List<String> replyTo, {
        bool all = false,
        String from = 'alice@x.org',
        List<String> to = const ['me@example.com', 'bob@x.org'],
      }) {
        final d = ComposeDraft.reply(
          msg: row(from: from, to: to),
          replyTo: [
            for (final a in replyTo) Person.fromJson({'address': a}),
          ],
          bodyText: '',
          all: all,
          ownAddresses: {'me@example.com'},
          attribution: '',
        );
        return [d.to, d.cc];
      }

      expect(reply(['help@x.org']), [
        ['help@x.org'],
        <String>[],
      ]);
      expect(reply(['help@x.org', 'bob@x.org'], all: true), [
        ['help@x.org', 'bob@x.org'],
        ['carol@x.org'],
      ]);
      // Not to oneself.
      expect(reply(['me@example.com']).first, ['alice@x.org']);
      // Own mail is followed up with those it went to.
      expect(reply(['help@x.org'], from: 'me@example.com').first, [
        'bob@x.org',
      ]);
      // A contact form that writes in the user's name.
      expect(
        reply(
          ['visitor@x.org'],
          from: 'me@example.com',
          to: ['me@example.com'],
        ).first,
        ['visitor@x.org'],
      );
    });

    test('Re: is not doubled', () {
      expect(ComposeDraft.replySubject('RE: x'), 'RE: x');
      expect(ComposeDraft.replySubject('R: x'), 'R: x');
    });
  });

  test('ThemeSettings round-trips JSON', () {
    const s = ThemeSettings(
      seedColor: 0xFF00897B,
      themeMode: ThemeMode.dark,
      density: AppDensity.compact,
    );
    final back = ThemeSettings.fromJson(s.toJson());
    expect(back, s);
    expect(s.toJson()['seed_color'], '#00897b');
    expect(ThemeSettings.fromJson({}).themeMode, ThemeMode.system);
  });
}
