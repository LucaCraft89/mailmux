import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/admin/admin_screen.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late Map<String, Object?> status;
  late List<String> asked;
  var away = false;

  Map<String, Object?> last(String status, String step) => {
    'status': status,
    'step': step,
    'from': '0.1.0',
    'to': '0.2.0',
    'at': 1798243200,
  };

  setUp(() {
    away = false;
    asked = [];
    status = {
      'current': '0.1.0',
      'latest': {
        'version': '0.2.0',
        'url': 'https://example.com/r',
        'notes': 'Better in every way',
        'published_at': null,
      },
      'checked_at': '2026-12-25T10:00:00Z',
      'check_failed': false,
      'check_daily': true,
      'install': 'button',
      'last': null,
      'previous': null,
    };
  });

  Future<void> open(WidgetTester tester) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: (http.Request r) {
        switch ((r.method, r.url.path.replaceFirst('/api/v1', ''))) {
          case (_, '/setup'):
            return jsonResponse({'needs_setup': false});
          case (_, '/auth/me'):
            return jsonResponse(meJson());
          case (_, '/accounts'):
            return jsonResponse([accountJson()]);
          case (_, '/threads') || (_, '/mailboxes'):
            return jsonResponse(<Object>[]);
          case ('GET', '/admin/update'):
            if (away) return jsonResponse({'error': 'away'}, 502);
            return jsonResponse(status);
          case ('POST', '/admin/update/check'):
            asked.add('check');
            return jsonResponse(status);
          case ('POST', '/admin/update'):
            asked.add(
              (jsonDecode(r.body) as Map<String, dynamic>)['action'] as String,
            );
            status['last'] = last('running', 'asked');
            return jsonResponse(status);
          default:
            return jsonResponse({'error': 'not found'}, 404);
        }
      },
      size: const Size(420, 900),
    );
    tester
        .state<NavigatorState>(find.byType(Navigator).first)
        .push(
          MaterialPageRoute<void>(builder: (_) => const AdminScreen(tab: 4)),
        );
    await settle(tester);
  }

  testWidgets('installs, waits for the server and says how it went', (
    tester,
  ) async {
    await open(tester);
    expect(find.text('Mailmux 0.2.0 is available'), findsOneWidget);
    expect(find.text('Better in every way'), findsOneWidget);
    await tester.tap(find.byKey(const Key('update.install')));
    await settle(tester);
    expect(asked, isEmpty);
    await tester.tap(find.byKey(const Key('update.confirm')));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 500));
    expect(asked, ['update']);
    expect(find.text('Downloading'), findsOneWidget);

    away = true;
    await tester.pump(const Duration(seconds: 2));
    await tester.pump(const Duration(milliseconds: 100));
    expect(find.text('Waiting for the server to start'), findsOneWidget);

    away = false;
    status
      ..['current'] = '0.2.0'
      ..['latest'] = null
      ..['previous'] = '0.1.0'
      ..['last'] = last('done', 'update');
    await tester.pump(const Duration(seconds: 2));
    await settle(tester);
    expect(find.text('Updated to 0.2.0'), findsOneWidget);
    expect(
      find.text('This is the newest version', findRichText: true),
      findsNothing,
    );
    expect(find.textContaining('This is the newest version'), findsOneWidget);

    await tester.tap(find.byKey(const Key('update.rollback')));
    await settle(tester);
    expect(find.textContaining('is lost'), findsOneWidget);
    await tester.tap(find.byKey(const Key('update.confirm')));
    await tester.pump(const Duration(milliseconds: 500));
    expect(asked, ['update', 'rollback']);
    status['last'] = last('rolled_back', 'not_started');
    await tester.pump(const Duration(seconds: 2));
    await settle(tester);
    expect(find.byKey(const Key('update.rolled_back')), findsOneWidget);
  });

  testWidgets('shows the command where there is no button', (tester) async {
    status['install'] = 'docker';
    await open(tester);
    expect(find.text('deploy/update.sh'), findsOneWidget);
    expect(find.byKey(const Key('update.install')), findsNothing);
    await tester.tap(find.byKey(const Key('update.check')));
    await settle(tester);
    expect(asked, ['check']);
  });
}
