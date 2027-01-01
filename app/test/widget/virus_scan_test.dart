import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/features/mail/attachments.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  const files = [
    AttachmentInfo(
      partIndex: 2,
      filename: 'invoice.zip',
      contentType: 'application/zip',
      size: 2048,
      isInline: false,
      contentId: null,
    ),
    AttachmentInfo(
      partIndex: 3,
      filename: 'photo.jpg',
      contentType: 'image/jpeg',
      size: 4096,
      isInline: false,
      contentId: null,
    ),
  ];

  Future<List<String>> show(
    WidgetTester tester,
    Object? answer, {
    bool scanned = true,
  }) async {
    final calls = <String>[];
    http.Response handler(http.Request r) {
      final path = r.url.path.replaceFirst('/api/v1', '');
      if (path.startsWith('/messages/')) {
        calls.add(r.url.hasQuery ? '$path?${r.url.query}' : path);
      }
      switch (path) {
        case '/setup':
          return jsonResponse({'needs_setup': false});
        case '/auth/me':
          return jsonResponse(meJson());
        case '/accounts':
          return jsonResponse([accountJson()]);
        case '/prefs':
          return jsonResponse({'revision': 0, 'doc': <String, Object>{}});
        case '/messages/m1/viruses':
          return answer == null
              ? jsonResponse({'error': 'x'}, 500)
              : jsonResponse({'files': answer});
        case '/messages/m1/attachments/2':
          return r.url.query == 'infected=true'
              ? jsonResponse({'error': 'x'}, 500)
              : jsonResponse({'error': 'virus found: Eicar'}, 409);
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
                files: files,
                scanned: scanned,
              ),
            ),
          ),
        );
    await settle(tester);
    return calls;
  }

  testWidgets('an infected file is named and given only when insisted', (
    tester,
  ) async {
    final calls = await show(tester, [
      {'part_index': 2, 'status': 'infected', 'virus': 'Eicar'},
      {'part_index': 3, 'status': 'clean'},
    ]);
    expect(find.byKey(const Key('viruses.m1')), findsOneWidget);
    expect(find.textContaining('invoice.zip: Eicar'), findsOneWidget);
    expect(find.text('No known virus found in the others'), findsOneWidget);
    expect(find.text('Download all'), findsNothing, reason: 'one is left');

    await tester.tap(find.textContaining('invoice.zip ·'));
    await settle(tester);
    expect(find.byType(AlertDialog), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await settle(tester);
    expect(calls.last, '/messages/m1/attachments/2');

    await tester.tap(find.textContaining('invoice.zip ·'));
    await settle(tester);
    await tester.tap(find.byKey(const Key('virus.download')));
    await settle(tester);
    expect(calls.last, '/messages/m1/attachments/2?infected=true');
  });

  testWidgets('says when files are clean, or could not be checked', (
    tester,
  ) async {
    final calls = await show(tester, [
      {'part_index': 2, 'status': 'clean'},
      {'part_index': 3, 'status': 'clean'},
    ]);
    expect(find.text('No known virus found'), findsOneWidget);
    expect(find.byKey(const Key('viruses.m1')), findsNothing);
    await tester.tap(find.text('Download all'));
    await settle(tester);
    expect(calls.last, '/messages/m1/attachments.zip?parts=2%2C3');
  });

  testWidgets('a scanner that is down is not kept quiet', (tester) async {
    await show(tester, [
      {'part_index': 2, 'status': 'clean'},
      {'part_index': 3, 'status': 'unchecked'},
    ]);
    expect(find.text('Could not be checked for viruses'), findsOneWidget);
  });

  testWidgets('without a scanner nothing is said', (tester) async {
    final calls = await show(tester, null, scanned: false);
    expect(calls.where((c) => !c.endsWith('/thumbnail')), isEmpty);
    expect(find.textContaining('virus'), findsNothing);
  });
}
