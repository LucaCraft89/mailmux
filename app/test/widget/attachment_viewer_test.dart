import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/features/mail/attachment_viewer.dart';
import 'package:mailmux/features/mail/attachments.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

final _png = base64Decode(
  'iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR4nGP8//8/'
  'AwMDEwMDAwMDAwAkBgMB/DXemwAAAABJRU5ErkJggg==',
);

AttachmentInfo _file(int part, String? name, String type) => AttachmentInfo(
  partIndex: part,
  filename: name,
  contentType: type,
  size: 2048,
  isInline: false,
  contentId: null,
);

void main() {
  test('what can be shown', () {
    PreviewKind? of(String? name, [String type = 'application/octet-stream']) =>
        previewKind(_file(1, name, type));
    expect(of('Foto.JPG'), PreviewKind.image);
    expect(of('a.pdf'), PreviewKind.pdf);
    expect(of(null, 'application/pdf'), PreviewKind.pdf);
    expect(of('conto.csv'), PreviewKind.text);
    expect(of('b.docx'), PreviewKind.office);
    expect(of('Fattura.EML'), PreviewKind.mail);
    expect(of(null, 'message/rfc822'), PreviewKind.mail);
    expect(of('a.zip'), null);
    // Script can hide in these.
    expect(of('a.svg', 'image/svg+xml'), null);
    expect(of('a.html', 'text/html'), null);
  });

  testWidgets('goes from file to file, and says what it cannot show', (
    tester,
  ) async {
    final calls = <String>[];
    http.Response handler(http.Request r) {
      final path = r.url.path.replaceFirst('/api/v1', '');
      if (path.startsWith('/messages/')) calls.add(path);
      switch (path) {
        case '/setup':
          return jsonResponse({'needs_setup': false});
        case '/auth/me':
          return jsonResponse(meJson());
        case '/accounts':
          return jsonResponse([accountJson()]);
        case '/prefs':
          return jsonResponse({'revision': 0, 'doc': <String, Object>{}});
        case '/messages/m1/attachments/2/thumbnail':
        case '/messages/m1/attachments/2':
          return http.Response.bytes(_png, 200);
        case '/messages/m1/attachments/3/text':
          return jsonResponse({'text': 'Listino 2027\nPane', 'cut': true});
        case '/messages/m1/attachments/5/text':
          return jsonResponse({'text': null, 'cut': false});
        case '/messages/m1/attachments/6/text':
          return jsonResponse({'error': 'virus found: X'}, 409);
        default:
          return jsonResponse(<Object>[]);
      }
    }

    await pumpApp(
      tester,
      handler: handler,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
    );
    tester
        .state<NavigatorState>(find.byType(Navigator))
        .push(
          MaterialPageRoute<void>(
            builder: (_) => Scaffold(
              body: AttachmentChips(
                messageId: 'm1',
                scanned: false,
                files: [
                  _file(2, 'foto.png', 'image/png'),
                  _file(3, 'listino.docx', 'application/octet-stream'),
                  _file(4, 'tutto.zip', 'application/zip'),
                  _file(5, 'vuoto.odt', 'application/octet-stream'),
                  _file(6, 'nota.txt', 'text/plain'),
                ],
              ),
            ),
          ),
        );
    await settle(tester);
    expect(calls, ['/messages/m1/attachments/2/thumbnail']);
    calls.clear();
    // A picture is a tile, the rest are chips, and one is for all of them.
    expect(find.byKey(const Key('picture.2')), findsOneWidget);
    expect(find.byType(ActionChip), findsNWidgets(4 + 1));
    expect(find.byKey(const Key('files.all.m1')), findsOneWidget);

    await tester.tap(find.byKey(const Key('picture.2')));
    await settle(tester);
    expect(calls, ['/messages/m1/attachments/2']);
    // The archive is not among them.
    expect(find.text('1 of 4'), findsOneWidget);
    expect(find.byType(InteractiveViewer), findsOneWidget);

    await tester.tap(find.byKey(const Key('attachment.next')));
    await settle(tester);
    expect(find.textContaining('Listino 2027'), findsOneWidget);
    expect(find.textContaining('Only the text'), findsOneWidget);
    expect(find.textContaining('only the start'), findsOneWidget);

    await tester.sendKeyEvent(LogicalKeyboardKey.arrowRight);
    await settle(tester);
    expect(find.textContaining('No text found'), findsOneWidget);

    await tester.sendKeyEvent(LogicalKeyboardKey.arrowRight);
    await settle(tester);
    expect(find.text('Virus found'), findsOneWidget);
    expect(
      tester
          .widget<IconButton>(find.byKey(const Key('attachment.next')))
          .onPressed,
      null,
    );

    await tester.sendKeyEvent(LogicalKeyboardKey.escape);
    await settle(tester);
    expect(find.byKey(const Key('attachment.viewer')), findsNothing);
  });

  testWidgets('a mail attached to a mail attached to a mail', (tester) async {
    final calls = <String>[];
    Map<String, Object?> mail(
      String subject,
      String text,
      List<Object> files,
    ) => {
      'subject': subject,
      'from': {'name': 'Anna', 'address': 'anna@x.example'},
      'to': [
        {'name': null, 'address': 'me@x.example'},
      ],
      'cc': <Object>[],
      'date': '2026-12-30T10:00:00Z',
      'text': text,
      'html': null,
      'attachments': files,
      'remote_content_blocked': false,
      'virus_scan': false,
    };
    http.Response handler(http.Request r) {
      final path = r.url.path.replaceFirst('/api/v1', '');
      if (path.startsWith('/messages/')) calls.add(path);
      return switch (path) {
        '/setup' => jsonResponse({'needs_setup': false}),
        '/auth/me' => jsonResponse(meJson()),
        '/accounts' => jsonResponse([accountJson()]),
        '/prefs' => jsonResponse({'revision': 0, 'doc': <String, Object>{}}),
        '/messages/m1.3/mail' => jsonResponse(
          mail('Outer', 'See the one attached', [
            {
              'part_index': 2,
              'filename': 'inner.eml',
              'content_type': 'application/octet-stream',
              'size': 10,
              'is_inline': false,
            },
          ]),
        ),
        '/messages/m1.3.2/mail' => jsonResponse(mail('Inner', 'Here I am', [])),
        _ => jsonResponse(<Object>[]),
      };
    }

    await pumpApp(
      tester,
      handler: handler,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
    );
    tester
        .state<NavigatorState>(find.byType(Navigator))
        .push(
          MaterialPageRoute<void>(
            builder: (_) => Scaffold(
              body: AttachmentChips(
                messageId: 'm1',
                scanned: false,
                files: [_file(3, null, 'message/rfc822')],
              ),
            ),
          ),
        );
    await settle(tester);
    await tester.tap(find.byType(ActionChip));
    await settle(tester);
    expect(find.text('Outer'), findsOneWidget);
    expect(find.text('From: Anna <anna@x.example>'), findsOneWidget);
    await tester.tap(find.byType(ActionChip));
    await settle(tester);
    expect(find.text('Inner'), findsOneWidget);
    expect(find.textContaining('Here I am'), findsWidgets);
    expect(calls, ['/messages/m1.3/mail', '/messages/m1.3.2/mail']);
  });
}
