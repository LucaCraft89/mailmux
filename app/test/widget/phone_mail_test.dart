import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/mail/html_document.dart';
import 'package:mailmux/features/mail/html_view.dart';
import 'package:mailmux/features/mail/message_text.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

/// Reading on a phone: the whole width, the wide view and codes to copy.
void main() {
  const subject = 'Your login code for a proxy with quite a long name';

  Future<void> open(
    WidgetTester tester, {
    Size size = const Size(390, 900),
    String trust = 'normal',
    Object? wide,
  }) async {
    final row = {
      'id': 'm0',
      'account_id': accountId,
      'thread_id': 't0',
      'subject': subject,
      'from_addr': 'ann@example.org',
      'from_name': 'Ann',
      'to_addrs': ['me@example.com'],
      'is_seen': true,
      'mailboxes': ['inbox:INBOX'],
    };
    final thread = {
      ...threadJson('t0', subject),
      'code': '498323',
      'trust': trust,
    };
    Map<String, Object?> file(
      String? name,
      String type, {
      bool shown = false,
    }) => {
      'filename': name,
      'content_type': type,
      'size': 600,
      'is_inline': name == null || shown,
      'in_body': shown,
      'part_index': 1,
    };
    await pumpApp(
      tester,
      size: size,
      handler: (http.Request req) => switch (req.url.path) {
        '/api/v1/setup' => jsonResponse({'needs_setup': false}),
        '/api/v1/auth/me' => jsonResponse(meJson()),
        '/api/v1/accounts' => jsonResponse([accountJson()]),
        '/api/v1/mailboxes' => jsonResponse(<Object>[]),
        '/api/v1/prefs' => jsonResponse({
          'revision': 1,
          'doc': {
            'layout': {'wide_mail': wide},
          },
        }),
        '/api/v1/threads' => jsonResponse([thread]),
        '/api/v1/threads/t0' => jsonResponse([row]),
        '/api/v1/messages/m0' => jsonResponse({
          ...row,
          'text': 'Your code is 498323',
          'html': '<p>Your code is 498323</p>',
          'code': '498323',
          'attachments': [
            file('icon.png', 'image/png', shown: true),
            {...file(null, 'message/delivery-status'), 'is_inline': false},
          ],
          'trust': {'level': trust, 'reasons': <Object>[]},
        }),
        _ => jsonResponse({'error': 'not found'}, 404),
      },
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
    );
  }

  testWidgets('a code is copied from the list and the message', (tester) async {
    final copied = <String>[];
    final messenger = tester.binding.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(SystemChannels.platform, (call) async {
      if (call.method == 'Clipboard.setData') {
        copied.add((call.arguments as Map)['text'] as String);
      }
      return null;
    });
    addTearDown(
      () => messenger.setMockMethodCallHandler(SystemChannels.platform, null),
    );
    await open(tester);
    expect(find.text('Copy code: 498323'), findsOneWidget);
    await tester.tap(find.byKey(const Key('code.t0')));
    await settle(tester);
    expect(copied, ['498323']);
    await tester.tap(find.text(subject));
    await settle(tester);
    await tester.tap(find.byKey(const Key('messageCode.m0')));
    await settle(tester);
    expect(copied, ['498323', '498323']);
    await tester.pump(const Duration(seconds: 10));
  });

  testWidgets('no code from mail that looks wrong', (tester) async {
    await open(tester, trust: 'caution');
    expect(find.byKey(const Key('code.t0')), findsNothing);
    await tester.tap(find.text(subject));
    await settle(tester);
    expect(find.byKey(const Key('messageCode.m0')), findsNothing);
  });

  testWidgets('mail fills a phone, and can be shown wide', (tester) async {
    await open(tester);
    await tester.tap(find.text(subject));
    await settle(tester);
    expect(find.byKey(const Key('thread.subject')), findsOneWidget);
    expect(tester.getSize(find.byType(MessageText)).width, 390);
    MailHtmlView view() => tester.widget(find.byType(MailHtmlView));
    expect((view().bleed, view().wide), (true, false));

    // A picture in the mail is not listed again; parts of a bounce have names.
    expect(find.text('icon.png'), findsNothing);
    expect(find.textContaining('Delivery report'), findsOneWidget);

    await tester.ensureVisible(find.byKey(const Key('messageMore.m0')));
    await tester.tap(find.byKey(const Key('messageMore.m0')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('wide.m0')));
    await settle(tester);
    expect(view().wide, isTrue);
    expect(tester.takeException(), isNull);
  });

  testWidgets('the settings show mail wide', (tester) async {
    await open(tester, wide: true);
    await tester.tap(find.text(subject));
    await settle(tester);
    expect(tester.widget<MailHtmlView>(find.byType(MailHtmlView)).wide, isTrue);
  });

  testWidgets('a wide screen keeps its margins', (tester) async {
    await open(tester, size: const Size(1400, 900));
    await tester.tap(find.textContaining(subject).first);
    await settle(tester);
    expect(
      tester.widget<MailHtmlView>(find.byType(MailHtmlView)).bleed,
      isFalse,
    );
  });

  test('layouts for wide screens give way on narrow ones', () {
    expect(buildSandboxedDocument('x'), contains('@media(max-width:599px)'));
    expect(buildSandboxedDocument('x', fit: false), isNot(contains('@media')));
    expect(buildSandboxedDocument('x'), contains('<html class="fit"'));
  });
}
