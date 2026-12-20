import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/api/models.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  test('backup tag comes from its file name', () {
    BackupInfo b(String name) =>
        BackupInfo(name: name, size: 1, createdAt: null);
    expect(b('mailmux-20261220T020000Z.mmbak').tag, '');
    expect(b('mailmux-20261220T020000Z-manual.mmbak').tag, 'manual');
    expect(b('mailmux-20261220T020000Z-pre-migrate.mmbak').tag, 'pre-migrate');
  });

  testWidgets('admin lists backups and takes one now', (tester) async {
    final reqs = <http.Request>[];
    final backups = <Map<String, Object>>[
      {
        'name': 'mailmux-20261219T020000Z.mmbak',
        'size': 8149,
        'created_at': '2026-12-19T02:00:00Z',
      },
    ];
    await pumpApp(
      tester,
      stored: {
        'server_url': 'https://mail.example.com',
        'session_token': 'tok',
      },
      requests: reqs,
      handler: (req) => switch ((req.method, req.url.path)) {
        (_, '/api/v1/setup') => jsonResponse({'needs_setup': false}),
        (_, '/api/v1/auth/me') => jsonResponse(meJson()),
        (_, '/api/v1/accounts' || '/api/v1/threads') => jsonResponse([]),
        (_, '/api/v1/admin/users') => jsonResponse([meJson()]),
        ('GET', '/api/v1/admin/backups') => jsonResponse({
          'interval_hours': 24,
          'keep': 14,
          'dir': '/var/lib/mailmux/backups',
          'backups': backups,
        }),
        ('POST', '/api/v1/admin/backups') => () {
          final b = {
            'name': 'mailmux-20261220T030000Z-manual.mmbak',
            'size': 8200,
            'created_at': '2026-12-20T03:00:00Z',
          };
          backups.insert(0, b);
          return jsonResponse(b);
        }(),
        _ => jsonResponse({'error': 'not found'}, 404),
      },
    );
    await tester.tap(find.text('Administration'));
    await settle(tester);
    await tester.tap(find.byKey(const Key('admin.tab.backups')));
    await settle(tester);
    expect(find.text('Every 24 h · keeps the newest 14'), findsOneWidget);
    expect(find.text('Scheduled · 8 KB'), findsOneWidget);

    await tester.tap(find.byKey(const Key('admin.backupNow')));
    await settle(tester);
    expect(
      reqs.where((r) => r.method == 'POST' && r.url.path.endsWith('/backups')),
      hasLength(1),
    );
    expect(find.text('Backup saved'), findsOneWidget);
    expect(find.text('Manual · 8 KB'), findsOneWidget);
    expect(
      find.byKey(
        const Key('admin.backup.mailmux-20261220T030000Z-manual.mmbak'),
      ),
      findsOneWidget,
    );
  });
}
