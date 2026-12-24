import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/providers.dart';
import 'html_document.dart';
import 'quoted.dart';
import '../theme/theme_settings.dart';
import 'html_view_io.dart'
    if (dart.library.js_interop) 'html_view_web.dart'
    as impl;

/// Renders sanitised mail HTML safely:
/// * web: a sandboxed iframe without scripts;
/// * Android / Windows: a web view with JavaScript and network loads off;
/// * elsewhere (tests, Linux): the plain-text part.
class MailHtmlView extends ConsumerStatefulWidget {
  const MailHtmlView({super.key, required this.html, required this.text});
  final String html;
  final String text;

  @override
  ConsumerState<MailHtmlView> createState() => _MailHtmlViewState();
}

/// Heights seen, so that a message scrolled back to does not jump.
final _heights = <int, double>{};

class _MailHtmlViewState extends ConsumerState<MailHtmlView> {
  late String _document = buildSandboxedDocument(widget.html);
  late String _text = textOfHtml(widget.html);
  late double? _height = _heights[_document.hashCode];

  @override
  void didUpdateWidget(MailHtmlView old) {
    super.didUpdateWidget(old);
    if (old.html == widget.html) return;
    _document = buildSandboxedDocument(widget.html);
    _text = textOfHtml(widget.html);
    // The last height stays until the new one is known.
    _height = _heights[_document.hashCode] ?? _height;
  }

  void _measured(int document, double height) {
    if (_heights.length > 200) _heights.clear();
    _heights[document] = height;
    if (!mounted || document != _document.hashCode || height == _height) return;
    setState(() => _height = height);
  }

  @override
  Widget build(BuildContext context) {
    if (!ref.watch(htmlRenderingEnabledProvider) || !impl.htmlViewSupported()) {
      return PlainTextBody(text: widget.text);
    }
    final document = _document.hashCode;
    return LayoutBuilder(
      builder: (_, c) => SizedBox(
        height:
            _height ??
            estimateHtmlHeight(
              widget.html,
              _text,
              c.maxWidth.isFinite ? c.maxWidth : 600,
            ),
        child: ClipRRect(
          borderRadius: Corners.of(context, 12),
          child: impl.buildHtmlView(
            _document,
            onHeight: (h) => _measured(document, h),
            scroll: () =>
                mounted ? Scrollable.maybeOf(context)?.position : null,
          ),
        ),
      ),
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
