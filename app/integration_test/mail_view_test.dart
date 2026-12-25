import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:mailmux/features/mail/html_document.dart';
import 'package:mailmux/features/mail/html_view_io.dart';
import 'package:material_ui/material_ui.dart';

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
