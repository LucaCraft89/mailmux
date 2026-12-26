import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/features/mail/attachment_viewer.dart';
import 'package:mailmux/features/mail/file_pills.dart';
import 'package:mailmux/features/mail/thread_list.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  test('short names', () {
    expect(shortFileName('plan.pdf', 'pdf'), 'plan.pdf');
    expect(shortFileName('Quarterly report.pdf', 'pdf'), 'Quarterly rep…');
    expect(shortFileName('The new shed.blend', 'other'), 'The new….blend');
    expect(
      shortFileName(
        '👩‍👩‍👧 family pictures.zip',
        'archive',
      ).characters.length,
      14,
    );
  });

  Map<String, dynamic> file(String name, String kind, String type) => {
    'message_id': 'm1',
    'part_index': 1,
    'filename': name,
    'content_type': type,
    'size': 9,
    'kind': kind,
  };

  Future<void> open(WidgetTester tester, {bool pills = true}) async {
    await pumpApp(
      tester,
      stored: {
        'server_url': 'https://mail.example.com',
        'session_token': 'tok',
      },
      handler: (r) => switch (r.url.path) {
        '/api/v1/setup' => jsonResponse({'needs_setup': false}),
        '/api/v1/auth/me' => jsonResponse(meJson()),
        '/api/v1/accounts' => jsonResponse([accountJson()]),
        '/api/v1/prefs' => jsonResponse({
          'revision': 1,
          'doc': {
            if (!pills) 'layout': {'file_pills': false},
          },
        }),
        '/api/v1/threads' => jsonResponse([
          {
            ...threadJson('t0', 'The offer'),
            'has_attachments': true,
            'files': [
              file('Quarterly report.pdf', 'pdf', 'application/pdf'),
              file('photo.jpg', 'image', 'image/jpeg'),
            ],
            'file_count': 5,
          },
          threadJson('t1', 'No files'),
        ]),
        _ => jsonResponse({'error': 'not found'}, 404),
      },
    );
    await tester.pumpAndSettle();
  }

  final paperclip = find.descendant(
    of: find.byType(ThreadTile),
    matching: find.byIcon(Icons.attach_file),
  );

  testWidgets('a row names two files and opens them', (tester) async {
    await open(tester);
    expect(find.text('Quarterly rep…'), findsOneWidget);
    expect(find.text('photo.jpg'), findsOneWidget);
    expect(find.text('+3'), findsOneWidget);
    expect(paperclip, findsNothing);
    await tester.tap(find.text('photo.jpg'));
    await tester.pump();
    await tester.pump(const Duration(seconds: 1));
    expect(find.byType(AttachmentViewer), findsOneWidget);
  });

  testWidgets('or shows a paperclip', (tester) async {
    await open(tester, pills: false);
    expect(find.byType(FilePills), findsNothing);
    expect(paperclip, findsOneWidget);
  });
}
