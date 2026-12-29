import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/features/settings/settings_pages.dart';
import 'package:mailmux/features/settings/settings_screen.dart';
import 'package:mailmux/features/settings/settings_search.dart';
import 'package:mailmux/features/theme/theme_screen.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  test('finds by every word, titles first, whatever the accents', () {
    const all = [
      SettingsEntry('Look', hint: 'dark or light'),
      SettingsEntry('Dark mail'),
      SettingsEntry('Attività', within: 'Sessioni'),
    ];
    List<String> got(String q) =>
        findSettings(all, q).map((e) => e.title).toList();
    expect(got('dark'), ['Dark mail', 'Look']);
    expect(got('DARK light'), ['Look']);
    expect(got('attivita sess'), ['Attività']);
    expect(got('  '), isEmpty);
    expect(got('nope'), isEmpty);
  });

  testWidgets('leads to a setting on the page or to its own page', (
    tester,
  ) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: (r) => switch (r.url.path) {
        '/api/v1/setup' => jsonResponse({'needs_setup': false}),
        '/api/v1/auth/me' => jsonResponse(meJson()),
        '/api/v1/accounts' => jsonResponse([accountJson()]),
        '/api/v1/threads' || '/api/v1/mailboxes' => jsonResponse([]),
        _ => jsonResponse({'error': 'not found'}, 404),
      },
      size: const Size(420, 800),
    );
    tester
        .state<NavigatorState>(find.byType(Navigator).first)
        .push(MaterialPageRoute<void>(builder: (_) => const SettingsScreen()));
    await settle(tester);
    final field = find.byKey(const Key('settings.search'));

    await tester.enterText(field, 'undo send');
    await settle(tester);
    expect(find.byKey(const Key('settings.found.1')), findsNothing);
    await tester.tap(find.byKey(const Key('settings.found.0')));
    await settle(tester);
    expect(tester.testTextInput.isVisible, isFalse);
    final undo = find.byKey(const Key('settings.undoSend'));
    expect(undo.hitTestable(), findsOneWidget);

    await tester.enterText(field, 'zzz');
    await settle(tester);
    expect(find.byKey(const Key('settings.search.none')), findsOneWidget);
    await tester.tap(find.byKey(const Key('settings.search.clear')));
    await settle(tester);
    expect(undo.hitTestable(), findsOneWidget);

    await tester.enterText(field, 'corners');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await settle(tester);
    expect(find.byType(ThemeScreen), findsOneWidget);
    await tester.pageBack();
    await settle(tester);

    // On a page of its own, scrolled to and marked.
    await tester.enterText(field, 'reading pane wide');
    await settle(tester);
    await tester.tap(find.byKey(const Key('settings.found.0')));
    await settle(tester);
    expect(find.widgetWithText(AppBar, 'Reading'), findsOneWidget);
    expect(
      find.byKey(const Key('layout.readingPane')).hitTestable(),
      findsOneWidget,
    );
  });

  testWidgets('every page opens, on a small phone with large text too', (
    tester,
  ) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: (r) => switch (r.url.path) {
        '/api/v1/setup' => jsonResponse({'needs_setup': false}),
        '/api/v1/auth/me' => jsonResponse(meJson()),
        '/api/v1/accounts' => jsonResponse([accountJson()]),
        '/api/v1/threads' ||
        '/api/v1/mailboxes' ||
        '/api/v1/auth/sessions' => jsonResponse([]),
        _ => jsonResponse({'error': 'not found'}, 404),
      },
      size: const Size(340, 640),
    );
    tester.platformDispatcher.textScaleFactorTestValue = 1.5;
    addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
    tester
        .state<NavigatorState>(find.byType(Navigator).first)
        .push(MaterialPageRoute<void>(builder: (_) => const SettingsScreen()));
    await settle(tester);
    expect(find.text('1 connected'), findsOneWidget);
    for (final p in SettingsPage.values) {
      final row = find.byKey(Key('settings.page.${p.name}'));
      await tester.ensureVisible(row);
      await settle(tester);
      await tester.tap(row);
      await settle(tester);
      expect(find.byType(SettingsPageScreen), findsOneWidget, reason: p.name);
      expect(tester.takeException(), isNull, reason: p.name);
      await tester.pageBack();
      await settle(tester);
    }
  });
}
