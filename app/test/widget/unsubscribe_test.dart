import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/core/prefs/ui_prefs.dart';
import 'package:mailmux/features/mail/unsubscribe.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  test('picks one click, then email, then a page', () {
    UnsubscribeKind? kind(List<String> uris, [bool oneClick = false]) =>
        unsubscribeWay(ListUnsubscribe(uris: uris, oneClick: oneClick))?.kind;
    const page = 'https://news.example/u?x=1';
    const mail = 'mailto:out@news.example?subject=Stop%20it&body=a+b';
    expect(kind([mail, page], true), UnsubscribeKind.oneClick);
    expect(kind([page, mail]), UnsubscribeKind.mail);
    expect(kind([page]), UnsubscribeKind.page);
    expect(kind(['http://news.example/u'], true), UnsubscribeKind.page);
    expect(kind(['javascript:alert(1)', 'mailto:', '%%%']), isNull);
    expect(unsubscribeWay(null), isNull);

    final d = unsubscribeDraft(Uri.parse(mail), 'acc');
    expect((d.accountId, d.to.single), ('acc', 'out@news.example'));
    expect((d.subject, d.body), ('Stop it', 'a+b'));
  });

  group('in a message', () {
    const ask = {
      'layout': {'ask_images': true},
    };
    late List<http.Request> requests;
    late Map<String, dynamic> extra;
    late int status;
    late Map<String, dynamic> prefs;

    http.Response route(http.Request req) {
      requests.add(req);
      if (req.url.path == '/api/v1/prefs') {
        if (req.method == 'PATCH') {
          prefs =
              mergePatch(prefs, jsonDecode(req.body))! as Map<String, dynamic>;
        }
        return jsonResponse({'revision': requests.length, 'doc': prefs});
      }
      final row = {
        'id': 'm0',
        'account_id': accountId,
        'thread_id': 't0',
        'subject': 'Deals',
        'from_addr': 'promo@shop.example',
        'from_name': 'Shop',
        'to_addrs': ['me@example.com'],
        'is_seen': true,
        'mailboxes': ['inbox:INBOX'],
      };
      return switch (req.url.path) {
        '/api/v1/setup' => jsonResponse({'needs_setup': false}),
        '/api/v1/auth/me' => jsonResponse(meJson()),
        '/api/v1/accounts' => jsonResponse([accountJson()]),
        '/api/v1/mailboxes' => jsonResponse([]),
        '/api/v1/threads' => jsonResponse([threadJson('t0', 'Deals')]),
        '/api/v1/threads/t0' => jsonResponse([row]),
        '/api/v1/messages/m0/unsubscribe' => jsonResponse(
          status == 200 ? {'ok': true} : {'error': 'refused'},
          status,
        ),
        '/api/v1/messages/m0' => jsonResponse({
          ...row,
          'text': 'Buy now',
          'attachments': [],
          'remote_content_blocked': req.url.queryParameters['images'] != 'true',
          ...extra,
        }),
        _ => jsonResponse({'error': 'not found'}, 404),
      };
    }

    Future<void> open(WidgetTester tester) async {
      requests = [];
      await pumpApp(
        tester,
        stored: {
          'server_url': 'https://mail.example.com',
          'session_token': 't',
        },
        handler: route,
        size: const Size(1400, 900),
      );
      await tester.tap(find.text('Deals').first);
      await settle(tester);
    }

    setUp(() {
      status = 200;
      prefs = {};
      extra = {
        'list_unsubscribe': {
          'uris': ['https://shop.example/u'],
          'one_click': true,
        },
      };
    });

    testWidgets('asks first, then unsubscribes in one click', (tester) async {
      await open(tester);
      await tester.tap(find.byKey(const Key('unsubscribe.m0')));
      await settle(tester);
      expect(find.text('Unsubscribe from Shop?'), findsOneWidget);
      expect(requests.any((r) => r.method == 'POST'), isFalse);
      await tester.tap(find.byKey(const Key('unsubscribe.confirm')));
      await settle(tester);
      expect(textContaining('Asked Shop to stop'), findsWidgets);

      status = 502;
      await tester.tap(find.byKey(const Key('unsubscribe.m0')));
      await settle(tester);
      await tester.tap(find.byKey(const Key('unsubscribe.confirm')));
      await settle(tester);
      expect(textContaining('did not accept'), findsWidgets);
    });

    testWidgets('is not offered on suspicious mail', (tester) async {
      extra['trust'] = {'level': 'suspicious', 'reasons': <Object>[]};
      await open(tester);
      expect(find.text('Buy now'), findsWidgets);
      expect(find.byKey(const Key('unsubscribe.m0')), findsNothing);
    });

    testWidgets('shows remote images at once, but not of likely scams', (
      tester,
    ) async {
      bool asked() =>
          requests.any((r) => r.url.queryParameters['images'] == 'true');
      await open(tester);
      expect(asked(), isTrue);
      expect(find.byKey(const Key('showImages.m0')), findsNothing);
      await tester.pumpWidget(const SizedBox());
      extra['trust'] = {'level': 'suspicious', 'reasons': <Object>[]};
      await open(tester);
      expect(asked(), isFalse);
      expect(find.byKey(const Key('showImages.m0')), findsOneWidget);
    });

    testWidgets('shows remote images only when asked', (tester) async {
      prefs = {...ask};
      await open(tester);
      bool asked() =>
          requests.any((r) => r.url.queryParameters['images'] == 'true');
      expect(asked(), isFalse);
      await tester.tap(find.byKey(const Key('showImages.m0')));
      await settle(tester);
      expect(asked(), isTrue);
      expect(find.byKey(const Key('showImages.m0')), findsNothing);
      expect(prefs, ask);
    });

    testWidgets('always shows images from a sender until told to stop', (
      tester,
    ) async {
      prefs = {...ask};
      await open(tester);
      await tester.tap(find.byKey(const Key('alwaysImages.m0')));
      await settle(tester);
      expect(prefs, {
        ...ask,
        'images': {'promo@shop.example': true},
      });
      expect(find.byKey(const Key('showImages.m0')), findsNothing);
      await tester.tap(find.byKey(const Key('messageMore.m0')));
      await settle(tester);
      await tester.tap(find.byKey(const Key('stopImages.m0')));
      await settle(tester);
      expect(prefs, {...ask, 'images': <String, dynamic>{}});
      expect(find.byKey(const Key('showImages.m0')), findsOneWidget);
    });

    testWidgets('loads a known sender at once, unless the mail looks forged', (
      tester,
    ) async {
      bool asked() =>
          requests.any((r) => r.url.queryParameters['images'] == 'true');
      prefs = {
        ...ask,
        'images': {'promo@shop.example': true},
      };
      extra['trust'] = {'level': 'caution', 'reasons': <Object>[]};
      await open(tester);
      expect(asked(), isFalse);
      expect(find.byKey(const Key('showImages.m0')), findsOneWidget);
      await tester.pumpWidget(const SizedBox());
      extra.remove('trust');
      await open(tester);
      expect(asked(), isTrue);
      expect(find.byKey(const Key('showImages.m0')), findsNothing);
    });
  });
}
