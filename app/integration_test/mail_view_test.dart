import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:mailmux/features/mail/html_document.dart';
import 'package:mailmux/features/mail/html_view.dart';
import 'package:mailmux/features/mail/html_view_io.dart';
import 'package:mailmux/features/theme/theme_controller.dart';
import 'package:mailmux/l10n/l10n.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

/// Draws a formatted message with the web view of the device it runs on:
///   flutter test integration_test -d windows
/// With LOSE_RENDERER the caller ends the process that draws once
/// "MAIL VIEW SHOWS" is printed, and the message has to come back.
void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  const lose = bool.fromEnvironment('LOSE_RENDERER');

  final heights = <double>[];
  var failed = false;

  // The view of the system needs frames to come up.
  Future<double> shows(WidgetTester tester, [int times = 1]) async {
    for (var i = 0; i < 600 && heights.length < times && !failed; i++) {
      await tester.pump(const Duration(milliseconds: 200));
    }
    expect(failed, isFalse);
    expect(heights.length, greaterThanOrEqualTo(times));
    await tester.pump(const Duration(seconds: 1));
    return heights.last;
  }

  Future<void> open(WidgetTester tester, String html, double width) async {
    heights.clear();
    failed = false;
    await tester.pumpWidget(
      ProviderScope(
        child: MaterialApp(
          home: Scaffold(
            body: Align(
              alignment: Alignment.topLeft,
              child: SizedBox(
                width: width,
                height: 500,
                child: buildHtmlView(
                  buildSandboxedDocument(html),
                  background: '#ffffff',
                  width: width,
                  onHeight: heights.add,
                  onFailed: ({required noWebKit}) => failed = true,
                  scroll: () => null,
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  testWidgets('a formatted message is drawn', (tester) async {
    await open(
      tester,
      '<div style="height:400px;background:#1c871e;color:#fff;font-size:32px">'
      'It works</div><script>document.body.style.height="3000px"</script>'
      '<img src="x" onerror="document.body.style.height=\'3000px\'">',
      360,
    );
    expect(await shows(tester), inInclusiveRange(400, 480));
    // ignore: avoid_print
    print('MAIL VIEW SHOWS');
    if (lose) {
      // Until the caller has ended the process.
      await shows(tester, heights.length + 1);
    }
  });

  testWidgets('a short message takes little room', (tester) async {
    await open(tester, '<p>Hello</p>', 360);
    expect(await shows(tester), inInclusiveRange(20, 100));
  });

  testWidgets('two fingers make a message bigger', (tester) async {
    SharedPreferences.setMockInitialValues({});
    final prefs = await SharedPreferences.getInstance();
    await tester.pumpWidget(
      ProviderScope(
        overrides: [sharedPreferencesProvider.overrideWithValue(prefs)],
        child: MaterialApp(
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          home: const Scaffold(
            body: SingleChildScrollView(
              child: MailHtmlView(
                html:
                    '<div style="height:300px;background:#1c871e">Pinch</div>',
                text: 'Pinch',
              ),
            ),
          ),
        ),
      ),
    );
    final mail = find.byKey(const Key('mail.aside'));
    double height() => tester.getSize(mail).height;
    for (var i = 0; i < 300 && (height() < 300 || height() > 340); i++) {
      await tester.pump(const Duration(milliseconds: 200));
    }
    final before = height();
    expect(before, inInclusiveRange(300, 340));
    final at = tester.getTopLeft(mail) + const Offset(150, 100);
    final a = await tester.startGesture(at);
    final b = await tester.startGesture(at + const Offset(60, 0), pointer: 9);
    for (var i = 0; i < 6; i++) {
      await b.moveBy(const Offset(10, 0));
      await tester.pump(const Duration(milliseconds: 50));
    }
    expect(height(), closeTo(before * 2, 1));
    expect(find.text('200%'), findsOneWidget);
    await a.up();
    await b.up();
    for (var i = 0; i < 10; i++) {
      await tester.pump(const Duration(milliseconds: 200));
    }
    expect(height(), closeTo(before * 2, 1));
    // The fingers gave the view the focus. It goes before the test does,
    // which starts the next one with a new focus manager.
    FocusManager.instance.primaryFocus?.unfocus();
    await tester.pump(const Duration(milliseconds: 200));
    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pump(const Duration(seconds: 1));
  });

  testWidgets('a wide message shrinks to the screen', (tester) async {
    await open(
      tester,
      '<span style="display:inline-block;width:900px;height:900px;'
      'background:#1c871e"></span>',
      360,
    );
    expect(await shows(tester), inInclusiveRange(330, 420));
  });
}
