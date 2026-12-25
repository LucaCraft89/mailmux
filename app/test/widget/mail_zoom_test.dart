import 'package:flutter/gestures.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/features/mail/html_view.dart';
import 'package:mailmux/features/mail/mail_zoom.dart';
import 'package:mailmux/features/theme/theme_controller.dart';
import 'package:mailmux/l10n/l10n.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

void main() {
  Future<ScrollController> show(WidgetTester tester, Widget child) async {
    final page = ScrollController();
    addTearDown(page.dispose);
    SharedPreferences.setMockInitialValues({});
    final prefs = await SharedPreferences.getInstance();
    await tester.pumpWidget(
      ProviderScope(
        overrides: [sharedPreferencesProvider.overrideWithValue(prefs)],
        child: MaterialApp(
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          home: Scaffold(
            body: ListView(
              controller: page,
              children: [child, const SizedBox(height: 3000)],
            ),
          ),
        ),
      ),
    );
    return page;
  }

  testWidgets('two fingers make text bigger, and say when it is as before', (
    tester,
  ) async {
    final page = await show(
      tester,
      PlainTextBody(text: List.filled(60, 'A line of the mail').join('\n')),
    );
    double size() => tester
        .widget<SelectableText>(find.byType(SelectableText))
        .style!
        .fontSize!;
    final before = size();
    final label = find.byKey(const Key('mail.zoom'));

    final a = await tester.startGesture(const Offset(300, 300));
    final b = await tester.startGesture(const Offset(400, 300), pointer: 9);
    await b.moveBy(const Offset(100, 0));
    await tester.pump();
    expect(size(), closeTo(before * 2, 0.1));
    await tester.pump(const Duration(milliseconds: 300));
    expect(
      find.descendant(of: label, matching: find.text('200%')),
      findsOneWidget,
    );
    // What was below the fingers is further down now.
    expect(page.offset, greaterThan(300));

    // Back to nearly the size it had: it stops there.
    await b.moveBy(const Offset(-97, 0));
    await tester.pump();
    expect(size(), before);
    expect(
      find.descendant(of: label, matching: find.text('Default size')),
      findsOneWidget,
    );
    await b.moveBy(const Offset(-53, 0));
    await tester.pump();
    expect(size(), closeTo(before * 0.7, 0.1), reason: 'the smallest');
    await a.up();
    await b.up();
    await tester.pump(const Duration(seconds: 1));
    await tester.pumpAndSettle();
    expect(label, findsNothing);
    expect(size(), closeTo(before * 0.7, 0.1));

    // One finger scrolls as ever.
    final at = page.offset;
    await tester.drag(find.byType(ListView), const Offset(0, -200));
    await tester.pumpAndSettle();
    expect(page.offset, greaterThan(at));
    expect(size(), closeTo(before * 0.7, 0.1));
  });

  testWidgets('a second finger stops the page that the first one moves', (
    tester,
  ) async {
    final page = await show(tester, const PlainTextBody(text: 'x\ny\nz\n'));
    final a = await tester.startGesture(const Offset(100, 20));
    await a.moveBy(const Offset(0, -30));
    await a.moveBy(const Offset(0, -10));
    await tester.pump();
    final at = page.offset;
    expect(at, greaterThan(0));
    final b = await tester.startGesture(const Offset(150, 10), pointer: 9);
    await a.moveBy(const Offset(0, 5));
    await a.moveBy(const Offset(0, -5));
    await tester.pump();
    expect(find.byKey(const Key('mail.zoom')), findsOneWidget);
    await a.up();
    await b.up();
    await tester.pumpAndSettle(const Duration(seconds: 1));
  });

  testWidgets('Ctrl and the wheel zoom in steps, past the default size', (
    tester,
  ) async {
    late double zoom;
    final side = ScrollController();
    addTearDown(side.dispose);
    await show(
      tester,
      MailZoom(
        sideways: side,
        builder: (_, z, {required busy, required handle}) {
          zoom = z;
          return SingleChildScrollView(
            controller: side,
            scrollDirection: Axis.horizontal,
            child: SizedBox(width: 800 * z, height: 200 * z),
          );
        },
      ),
    );
    final mouse = TestPointer(1, PointerDeviceKind.mouse);
    mouse.hover(const Offset(600, 100));
    for (var i = 0; i < 6; i++) {
      await tester.sendEventToBinding(
        const PointerScaleEvent(position: Offset(600, 100), scale: 1.03),
      );
      await tester.pump(const Duration(milliseconds: 50));
    }
    expect(zoom, closeTo(1.194, 0.01));
    expect(side.offset, closeTo(600 * 0.194, 5), reason: 'around the pointer');
    await tester.pumpAndSettle(const Duration(seconds: 2));
  });
}
