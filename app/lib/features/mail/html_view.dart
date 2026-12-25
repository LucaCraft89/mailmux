import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/providers.dart';
import '../../l10n/l10n.dart';
import 'html_document.dart';
import 'mail_colors.dart';
import 'quoted.dart';
import '../theme/theme_settings.dart';
import 'html_view_io.dart'
    if (dart.library.js_interop) 'html_view_web.dart'
    as impl;

/// Renders sanitised mail HTML safely:
/// * web: a sandboxed iframe without scripts;
/// * Android / Windows: a web view with JavaScript and network loads off;
/// * Linux: a picture that WebKitGTK draws, with links that work;
/// * elsewhere (tests), or when that fails: the plain-text part.
class MailHtmlView extends ConsumerStatefulWidget {
  const MailHtmlView({
    super.key,
    required this.html,
    required this.text,
    this.themed = false,
  });
  final String html;
  final String text;

  /// Plain mail stands on the app's background, in its colours.
  final bool themed;

  @override
  ConsumerState<MailHtmlView> createState() => _MailHtmlViewState();
}

/// Heights seen, so that a message scrolled back to does not jump.
final _heights = <int, double>{};

class _MailHtmlViewState extends ConsumerState<MailHtmlView> {
  late String _document;
  String _background = '#ffffff';
  ColorScheme? _colors;
  Timer? _soon;
  late String _text = textOfHtml(widget.html);
  double? _height;
  bool _failed = false;

  /// Linux without WebKitGTK.
  bool _noWebKit = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final cs = Theme.of(context).colorScheme;
    if (_colors == null) {
      _colors = cs;
      _build();
      _height = _heights[_document.hashCode];
    } else if (cs.surface != _colors!.surface ||
        cs.onSurface != _colors!.onSurface ||
        cs.primary != _colors!.primary) {
      // A theme fades in over many frames; wait for the last one.
      _colors = cs;
      _soon?.cancel();
      _soon = Timer(const Duration(milliseconds: 150), () {
        if (mounted) setState(_build);
      });
    }
  }

  @override
  void dispose() {
    _soon?.cancel();
    super.dispose();
  }

  void _build() {
    final cs = _colors!;
    final plain = widget.themed
        ? inThemeColors(widget.html, background: cs.surface, text: cs.onSurface)
        : null;
    _background = plain == null ? '#ffffff' : cssColor(cs.surface);
    _document = plain == null
        ? buildSandboxedDocument(widget.html)
        : buildSandboxedDocument(
            plain,
            colors: (
              background: cs.surface,
              text: cs.onSurface,
              link: cs.primary,
            ),
          );
  }

  @override
  void didUpdateWidget(MailHtmlView old) {
    super.didUpdateWidget(old);
    if (old.html == widget.html && old.themed == widget.themed) return;
    _build();
    _text = textOfHtml(widget.html);
    _failed = false;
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
    if (_failed) {
      return Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (_noWebKit)
            Padding(
              padding: const EdgeInsets.only(bottom: 12),
              child: Text(
                context.l10n.noWebKit,
                style: Theme.of(context).textTheme.bodySmall,
              ),
            ),
          PlainTextBody(text: widget.text),
        ],
      );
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
            background: _background,
            onHeight: (h) => _measured(document, h),
            onFailed: ({required noWebKit}) {
              if (!mounted) return;
              setState(() {
                _failed = true;
                _noWebKit = noWebKit;
              });
            },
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
