import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/mail/mail_controllers.dart';
import 'package:mailmux/features/mail/mail_view.dart';
import 'package:mailmux/features/shell/home_shell.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  http.Response handler(http.Request r) =>
      switch (r.url.path.replaceFirst('/api/v1', '')) {
        '/setup' => jsonResponse({'needs_setup': false}),
        '/auth/me' => jsonResponse(meJson()),
        '/accounts' => jsonResponse([accountJson()]),
        '/search' => jsonResponse({'threads': [], 'highlight': []}),
        _ => jsonResponse(<Object>[]),
      };

  testWidgets('back goes to the inbox before it leaves', (tester) async {
    await pumpApp(
      tester,
      size: const Size(411, 900),
      handler: handler,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
    );
    final home = tester.element(find.byType(HomeShell));
    final container = ProviderScope.containerOf(home);
    MailView view() => container.read(selectedViewProvider);
    bool leaves() =>
        ModalRoute.of(home)!.popDisposition != RoutePopDisposition.doNotPop;
    Future<void> back() async {
      await tester.binding.handlePopRoute();
      await settle(tester);
    }

    expect(leaves(), isTrue);
    container.read(selectedViewProvider.notifier).selectFolder(Folder.sent);
    await settle(tester);
    final bar = find.byKey(const Key('search.bar'));
    await tester.tap(bar);
    await tester.enterText(bar, 'hut');
    await tester.testTextInput.receiveAction(TextInputAction.search);
    await settle(tester);
    expect(view().isSearch, isTrue);

    // The suggestions, the drawer, the search, the folder.
    final panel = find.byKey(const Key('search.suggestions'));
    await tester.tap(bar);
    await settle(tester);
    expect(panel, findsOneWidget);
    await back();
    expect(panel, findsNothing);
    expect(view().isSearch, isTrue);
    await tester.tap(find.byIcon(Icons.menu));
    await settle(tester);
    expect(find.byType(MailDrawer), findsOneWidget);
    await back();
    expect(find.byType(MailDrawer), findsNothing);
    expect(view().isSearch, isTrue);
    await back();
    expect(view().folder, Folder.sent);
    await back();
    expect(view().folder, Folder.inbox);
    expect(leaves(), isTrue);

    // A tap elsewhere closes the suggestions too.
    await tester.tap(bar);
    await settle(tester);
    expect(panel, findsOneWidget);
    await tester.tapAt(const Offset(200, 850));
    await settle(tester);
    expect(panel, findsNothing);
  });
}
