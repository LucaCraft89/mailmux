import 'dart:convert';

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

  testWidgets('admin has backups copied elsewhere', (tester) async {
    final reqs = <http.Request>[];
    Map<String, Object?>? copy;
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
          'dir': '/b',
          'backups': [],
          'copy': copy,
        }),
        ('PUT', '/api/v1/admin/backups/copy') => () {
          final b = jsonDecode(req.body) as Map<String, dynamic>;
          if (b['secret'] == 'wrong') {
            return jsonResponse({'error': 'copy_auth'}, 400);
          }
          copy = {
            'kind': b['kind'],
            'url': b['url'],
            'username': b['username'],
            'region': '',
            'last_ok': null,
            'error': 'copy_unreachable',
          };
          return jsonResponse({'ok': true});
        }(),
        _ => jsonResponse({'error': 'not found'}, 404),
      },
    );
    await tester.tap(find.text('Administration'));
    await settle(tester);
    await tester.tap(find.byKey(const Key('admin.tab.backups')));
    await settle(tester);
    expect(find.text('Backups stay on this server only'), findsOneWidget);
    await tester.tap(find.byKey(const Key('admin.backupCopy.edit')));
    await settle(tester);
    Future<void> type(String key, String text) async {
      await tester.enterText(find.byKey(Key('admin.backupCopy.$key')), text);
      await settle(tester);
    }

    await type('url', 'https://cloud.example.com/dav');
    await type('user', 'me');
    await type('secret', 'wrong');
    await tester.tap(find.byKey(const Key('admin.backupCopy.save')));
    await settle(tester);
    expect(textContaining('refused the sign-in'), findsWidgets);
    await type('secret', 'right');
    await tester.tap(find.byKey(const Key('admin.backupCopy.save')));
    await settle(tester);
    expect(find.byKey(const Key('admin.backupCopy.save')), findsNothing);
    expect(find.text('Copied to another place'), findsOneWidget);
    expect(find.text("The other server can't be reached."), findsOneWidget);
  });
}
