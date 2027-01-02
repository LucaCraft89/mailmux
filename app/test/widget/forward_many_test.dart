import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/features/mail/compose_actions.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

const mb = 1024 * 1024;

Map<String, Object?> msg(
  String id, {
  String? hdr,
  bool draft = false,
  List<String> boxes = const ['inbox:INBOX'],
}) => {
  'id': id,
  'account_id': accountId,
  'message_id_hdr': hdr ?? '<$id@x.example>',
  'subject': 'About $id',
  'from_addr': 'bea@friends.example',
  'from_name': 'Bea',
  'to_addrs': ['me@example.com'],
  'cc_addrs': <String>[],
  'date': '2026-12-18T09:00:00Z',
  'snippet': '',
  'has_attachments': false,
  'is_seen': true,
  'is_flagged': false,
  'is_answered': false,
  'is_draft': draft,
  'mailboxes': boxes,
};

void main() {
  test('every message once, no drafts, nothing thrown away', () {
    MessageRow m(
      String id, {
      String? hdr,
      bool draft = false,
      List<String> boxes = const ['inbox:INBOX'],
    }) => MessageRow.fromJson(msg(id, hdr: hdr, draft: draft, boxes: boxes));
    List<String> ids(List<List<MessageRow>> t) => [
      for (final x in messagesToForward(t)) x.id,
    ];
    expect(
      ids([
        [
          m('a', hdr: '<1@x>'),
          m('b', draft: true),
          m('c', boxes: ['trash:Trash']),
        ],
        // The same message in another account.
        [m('d', hdr: '<1@x>'), m('e')],
      ]),
      ['a', 'e'],
    );
    // In the trash, that is what was chosen.
    expect(
      ids([
        [
          m('c', boxes: ['trash:Trash']),
        ],
      ]),
      ['c'],
    );
  });

  late List<String> asked;
  http.Response route(http.Request req, {int size = 1000}) {
    final path = req.url.path.replaceFirst('/api/v1', '');
    if (path.endsWith('/forward-files')) {
      expect(jsonDecode(req.body), {'as_attachment': true});
      final id = path.split('/')[2];
      asked.add(id);
      return jsonResponse({
        'attachments': [
          {
            'upload_id': 'u-$id',
            'filename': 'About $id.eml',
            'content_type': 'message/rfc822',
            'size': size,
          },
        ],
        'skipped': <String>[],
        'infected': <String>[],
      });
    }
    return switch (path) {
      '/setup' => jsonResponse({'needs_setup': false}),
      '/auth/me' => jsonResponse(meJson()),
      '/accounts' => jsonResponse([accountJson()]),
      '/mailboxes' => jsonResponse(<Object>[]),
      '/threads' => jsonResponse([
        threadJson('t0', 'Subject t0'),
        threadJson('t1', 'Subject t1'),
      ]),
      '/threads/t0' => jsonResponse([msg('m0'), msg('m1')]),
      '/threads/t1' => jsonResponse([msg('m2')]),
      _ => jsonResponse({'error': 'not found'}, 404),
    };
  }

  Future<void> forward(WidgetTester tester, {int size = 1000}) async {
    asked = [];
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: (req) => route(req, size: size),
    );
    for (final t in ['t0', 't1']) {
      await tester.tap(find.byKey(Key('select.$t')));
      await settle(tester, 4);
    }
    await tester.tap(find.byKey(const Key('bulk.more')));
    await settle(tester, 4);
    await tester.tap(find.byKey(const Key('bulk.forward')));
    await settle(tester);
    expect(asked, ['m0', 'm1', 'm2']);
  }

  testWidgets('ticked conversations go along as files', (tester) async {
    await forward(tester);
    for (final m in asked) {
      expect(find.textContaining('About $m.eml'), findsOneWidget);
    }
    expect(find.byKey(const Key('bulkBar')), findsNothing);
    expect(find.text('Getting the messages…'), findsNothing);
  });

  testWidgets('what does not fit is named', (tester) async {
    await forward(tester, size: 10 * mb);
    expect(find.text('Too large to forward: About m2.eml'), findsOneWidget);
    expect(find.textContaining('About m1.eml'), findsOneWidget);
  });
}
