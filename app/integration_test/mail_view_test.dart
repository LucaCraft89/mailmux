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

  testWidgets('a formatted message is drawn', (tester) async {
    final heights = <double>[];
    var failed = false;
    final document = buildSandboxedDocument(
      '<div style="height:400px;background:#1c871e;color:#fff;font-size:32px">'
      'It works</div><script>document.body.style.height="3000px"</script>',
    );
    await tester.pumpWidget(
      ProviderScope(
        child: MaterialApp(
          home: Scaffold(
            body: SizedBox(
              height: 500,
              child: buildHtmlView(
                document,
                background: '#ffffff',
                onHeight: heights.add,
                onFailed: ({required noWebKit}) => failed = true,
                scroll: () => null,
              ),
            ),
          ),
        ),
      ),
    );
    // The view of the system needs frames to come up.
    Future<void> shows(int times) async {
      for (var i = 0; i < 600 && heights.length < times && !failed; i++) {
        await tester.pump(const Duration(milliseconds: 200));
      }
      expect(failed, isFalse);
      expect(heights.length, greaterThanOrEqualTo(times));
      expect(heights.last, inInclusiveRange(400, 600));
      await tester.pump(const Duration(seconds: 1));
    }

    await shows(1);
    // ignore: avoid_print
    print('MAIL VIEW SHOWS');
    if (lose) {
      // Until the caller has ended the process.
      final before = heights.length;
      await shows(before + 1);
    }
  });
}
