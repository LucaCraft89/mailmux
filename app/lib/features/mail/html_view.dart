import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/providers.dart';
import 'html_document.dart';
import '../theme/theme_settings.dart';
import 'html_view_io.dart'
    if (dart.library.js_interop) 'html_view_web.dart'
    as impl;

/// Renders sanitised mail HTML safely:
/// * web: `<iframe sandbox="" srcdoc=...>` (no scripts, opaque origin);
/// * Android / Windows: a web view with JavaScript and network loads off;
/// * elsewhere (tests, Linux): the plain-text part.
class MailHtmlView extends ConsumerWidget {
  const MailHtmlView({super.key, required this.html, required this.text});
  final String html;
  final String text;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    if (!ref.watch(htmlRenderingEnabledProvider) || !impl.htmlViewSupported()) {
      return PlainTextBody(text: text);
    }
    return LayoutBuilder(
      builder: (context, c) {
        final h = estimateHtmlHeight(
          html,
          text,
          c.maxWidth.isFinite ? c.maxWidth : 600,
        );
        return SizedBox(
          height: h,
          child: ClipRRect(
            borderRadius: Corners.of(context, 12),
            child: impl.buildHtmlView(buildSandboxedDocument(html)),
          ),
        );
      },
    );
  }
}

class PlainTextBody extends StatelessWidget {
  const PlainTextBody({super.key, required this.text, this.highlight});
  final String text;
  final List<InlineSpan>? highlight;

  @override
  Widget build(BuildContext context) {
    return SelectableText.rich(
      TextSpan(text: highlight == null ? text : null, children: highlight),
      style: Theme.of(context).textTheme.bodyMedium,
    );
  }
}
