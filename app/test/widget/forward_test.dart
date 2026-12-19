import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/prefs/ui_prefs.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  final loggedIn = {
    'server_url': 'https://mail.example.com',
    'session_token': 'tok',
  };
  late List<Map<String, dynamic>> forwards;
  late Map<String, dynamic> prefs;

  setUp(() {
    forwards = [];
    prefs = {};
  });

  http.Response route(http.Request req) {
    final p = req.url.path;
    if (p == '/api/v1/prefs') {
      if (req.method == 'PATCH') {
        prefs =
            mergePatch(prefs, jsonDecode(req.body))! as Map<String, dynamic>;
      }
      return jsonResponse({'revision': 1, 'doc': prefs});
    }
    if (p == '/api/v1/messages/m0/forward-files') {
      final body = jsonDecode(req.body) as Map<String, dynamic>;
      forwards.add(body);
      final eml = body['as_attachment'] == true;
      return jsonResponse({
        'attachments': [
          {
            'upload_id': eml ? 'u-eml' : 'u-pdf',
            'filename': eml ? 'Subject t0.eml' : 'invoice.pdf',
            'content_type': eml ? 'message/rfc822' : 'application/pdf',
            'size': 2048,
          },
        ],
        'skipped': eml ? [] : ['huge.zip'],
      });
    }
    if (p.startsWith('/api/v1/threads/') && p.endsWith('/flags')) {
      return jsonResponse({'ok': true});
    }
    return switch (p) {
      '/api/v1/setup' => jsonResponse({'needs_setup': false}),
      '/api/v1/auth/me' => jsonResponse(meJson()),
      '/api/v1/accounts' => jsonResponse([accountJson()]),
      '/api/v1/mailboxes' => jsonResponse([]),
      '/api/v1/threads' => jsonResponse([threadJson('t0', 'Subject t0')]),
      '/api/v1/threads/t0' => jsonResponse([
        {
          'id': 'm0',
          'account_id': accountId,
          'thread_id': 't0',
          'subject': 'Subject t0',
          'from_addr': 'alice@example.com',
          'from_name': 'Alice',
          'to_addrs': ['me@example.com'],
          'is_seen': true,
          'mailboxes': ['INBOX'],
        },
      ]),
      '/api/v1/messages/m0' => jsonResponse({
        'id': 'm0',
        'account_id': accountId,
        'thread_id': 't0',
        'subject': 'Subject t0',
        'from_addr': 'alice@example.com',
        'text': 'Original words',
        'attachments': [],
      }),
      _ => jsonResponse({'error': 'not found'}, 404),
    };
  }

  Future<void> open(
    WidgetTester tester,
    Map<String, dynamic> doc, {
    Size size = const Size(1400, 900),
  }) async {
    prefs = doc;
    await pumpApp(
      tester,
      stored: loggedIn,
      handler: route,
      size: size,
      initialPrefs: cachedPrefs(doc),
    );
    await tester.tap(find.text('Subject t0').first);
    await settle(tester);
  }

  testWidgets('Forward on a message copies its files into the composer', (
    tester,
  ) async {
    await open(tester, {});
    await tester.tap(find.byKey(const Key('forward.m0')));
    await settle(tester);
    expect(forwards.single, {'as_attachment': false});
    expect(find.text('Fwd: Subject t0'), findsWidgets);
    expect(find.textContaining('Original words'), findsNWidgets(2));
    expect(find.textContaining('Forwarded message'), findsOneWidget);
    expect(find.textContaining('invoice.pdf'), findsWidgets);
    expect(find.textContaining('huge.zip'), findsOneWidget); // toast
  });

  testWidgets('the message menu forwards the original as an attachment', (
    tester,
  ) async {
    await open(tester, {});
    await tester.tap(find.byKey(const Key('messageMore.m0')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('forwardAttachment.m0')));
    await settle(tester);
    expect(forwards.single, {'as_attachment': true});
    expect(find.text('Fwd: Subject t0'), findsWidgets);
    expect(find.textContaining('Subject t0.eml'), findsWidgets);
    // Only the open message shows it, not the composer.
    expect(find.textContaining('Original words'), findsOneWidget);
  });

  testWidgets('Forward and Reply can sit on the toolbar', (tester) async {
    await open(tester, {
      'actions': {
        'toolbar': ['reply', 'forward'],
      },
    });
    expect(find.byKey(const Key('action.reply')), findsOneWidget);
    await tester.tap(find.byKey(const Key('action.forward')));
    await settle(tester);
    expect(forwards.single, {'as_attachment': false});
    expect(find.text('Fwd: Subject t0'), findsWidgets);
  });

  testWidgets('by default Reply all and Forward are in the More menu', (
    tester,
  ) async {
    await open(tester, {});
    expect(find.byKey(const Key('action.forward')), findsNothing);
    await tester.tap(find.byKey(const Key('action.more')));
    await settle(tester);
    expect(find.byKey(const Key('menu.reply_all')), findsOneWidget);
    await tester.tap(find.byKey(const Key('menu.forward')));
    await settle(tester);
    expect(forwards.single, {'as_attachment': false});
  });

  testWidgets('phones use the customised toolbar too', (tester) async {
    await open(tester, {
      'actions': {
        'toolbar': ['forward', 'trash'],
      },
    }, size: const Size(390, 844));
    expect(find.byKey(const Key('action.forward')), findsOneWidget);
    expect(find.byKey(const Key('action.archive')), findsNothing);
    await tester.tap(find.byKey(const Key('action.more')));
    await settle(tester);
    expect(find.byKey(const Key('menu.archive')), findsOneWidget);
    await tester.tapAt(const Offset(10, 800)); // close the menu
    await settle(tester);
    await tester.tap(find.byKey(const Key('action.forward')));
    await settle(tester);
    // The full-screen composer is titled Forward, not Reply.
    expect(find.text('Forward'), findsWidgets);
    expect(find.text('Reply'), findsNothing);
  });
}
