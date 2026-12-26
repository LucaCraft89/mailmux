import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/features/settings/app_update.dart';
import 'package:mailmux/features/settings/report_problem.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  test('the form gets versions, the system and kinds of accounts', () {
    const facts = ReportFacts(
      app: '0.1.0-beta.4',
      server: '0.1.0-beta.3',
      system: (kind: 'Android', detail: 'Phone & more'),
      providers: {'gmail', 'imap'},
    );
    expect(facts.form.host, 'github.com');
    expect(facts.form.path, '/LucaCraft89/mailmux/issues/new');
    expect(facts.form.queryParameters, {
      'template': 'bug_report.yml',
      'version': 'app 0.1.0-beta.4, server 0.1.0-beta.3, Phone & more',
      'app': 'Android',
      'provider': 'gmail, imap',
    });
  });

  for (final version in ['0.1.0-beta.3', null]) {
    testWidgets('shows first what goes in, server ${version ?? 'older'}', (
      tester,
    ) async {
      String? copied;
      tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        SystemChannels.platform,
        (call) async {
          if (call.method == 'Clipboard.setData') {
            copied = (call.arguments as Map)['text'] as String;
          }
          return null;
        },
      );
      await pumpApp(
        tester,
        stored: const {
          'server_url': 'https://mail.example.com',
          'session_token': 'tok',
        },
        overrides: [
          appVersionProvider.overrideWithValue('0.1.0-beta.4'),
          systemInfoProvider.overrideWithValue((
            kind: 'Android',
            detail: 'Phone',
          )),
        ],
        handler: (r) => switch (r.url.path) {
          '/api/v1/setup' => jsonResponse({'needs_setup': false}),
          '/api/v1/auth/me' => jsonResponse(meJson()),
          '/api/v1/accounts' => jsonResponse([accountJson()]),
          '/api/v1/threads' => jsonResponse(<Object>[]),
          '/api/v1/version' when version != null => jsonResponse({
            'version': version,
          }),
          _ => jsonResponse({'error': 'not found'}, 404),
        },
      );
      await tester.tap(find.text('Settings'));
      await settle(tester);
      final report = find.byKey(const Key('about.report'));
      await tester.scrollUntilVisible(
        report,
        600,
        scrollable: find.byType(Scrollable).last,
      );
      await settle(tester);
      expect(
        textContaining('Server 0.1.0-beta.3'),
        version == null ? findsNothing : findsWidgets,
      );
      await tester.tap(report);
      await settle(tester);
      await tester.tap(find.byKey(const Key('report.copy')));
      await settle(tester);
      expect(
        copied,
        'App: 0.1.0-beta.4\nServer: ${version ?? 'unknown'}\n'
        'System: Android, Phone\nAccounts: imap',
      );
      expect(copied, isNot(contains('@')));
    });
  }
}
