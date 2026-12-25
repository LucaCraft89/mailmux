import 'dart:async';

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
    final heights = StreamController<double>();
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
                onFailed: ({required noWebKit}) =>
                    heights.addError('the view failed'),
                scroll: () => null,
              ),
            ),
          ),
        ),
      ),
    );
    final heard = StreamIterator(heights.stream);
    Future<void> shows() async {
      expect(
        await tester.runAsync(
          () => heard.moveNext().timeout(const Duration(minutes: 2)),
        ),
        isTrue,
      );
      expect(heard.current, inInclusiveRange(400, 600));
      await tester.pump(const Duration(seconds: 1));
    }

    await shows();
    // ignore: avoid_print
    print('MAIL VIEW SHOWS');
    if (lose) await shows();
  });
}
