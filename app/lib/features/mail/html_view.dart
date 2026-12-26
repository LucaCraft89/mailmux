import 'dart:async';
import 'dart:math';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/providers.dart';
import '../../l10n/l10n.dart';
import 'html_document.dart';
import 'mail_colors.dart';
import 'mail_zoom.dart';
import 'quoted.dart';
import '../theme/app_fonts.dart';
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
    this.bleed = false,
    this.wide = false,
  });
  final String html;
  final String text;

  /// Plain mail stands on the app's background, in its colours.
  final bool themed;

  /// From edge to edge: the mail keeps its own distance to them.
  final bool bleed;

  /// As on a computer, to be moved sideways.
  final bool wide;

  @override
  ConsumerState<MailHtmlView> createState() => _MailHtmlViewState();
}

/// What a computer shows of a message at least.
const wideMailWidth = 700.0;

/// The text's distance to the edges of a screen it fills.
const mailSide = 16.0;

/// Heights seen, so that a message scrolled back to does not jump.
final _heights = <int, double>{};

class _MailHtmlViewState extends ConsumerState<MailHtmlView> {
  late String _document;
  String _background = '#ffffff';
  ColorScheme? _colors;
  Timer? _soon;
  final _aside = ScrollController();
  late String _text = textOfHtml(widget.html);
  double? _height;

  /// What the mail is laid out for.
  double? _width;
  bool _failed = false;

  /// Linux without WebKitGTK.
  bool _noWebKit = false;

  @override
  void initState() {
    super.initState();
    ref.listenManual(googleSansProvider, (_, _) {
      if (_colors != null) setState(_build);
    });
  }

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
    _aside.dispose();
    super.dispose();
  }

  void _build() {
    final cs = _colors!;
    final fonts =
        ref.read(googleSansProvider).value?.mailStyle(widget.html) ?? '';
    final plain = widget.themed
        ? inThemeColors(widget.html, background: cs.surface, text: cs.onSurface)
        : null;
    // On a dark screen a white page is too bright: its colours change too.
    final dim =
        plain == null && widget.themed && cs.brightness == Brightness.dark;
    if (dim) {
      _background = cssColor(cs.surface);
      _document = buildSandboxedDocument(
        inDarkColors(widget.html, background: cs.surface, text: cs.onSurface),
        fit: !widget.wide,
        side: 8,
        dim: true,
        fonts: fonts,
        colors: (background: cs.surface, text: cs.onSurface, link: cs.primary),
      );
      return;
    }
    _background = plain == null ? '#ffffff' : cssColor(cs.surface);
    _document = plain == null
        ? buildSandboxedDocument(widget.html, fit: !widget.wide, fonts: fonts)
        : buildSandboxedDocument(
            plain,
            fit: !widget.wide,
            side: widget.bleed ? mailSide : 0,
            fonts: fonts,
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
    if (old.html == widget.html &&
        old.themed == widget.themed &&
        old.bleed == widget.bleed &&
        old.wide == widget.wide) {
      return;
    }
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

  Widget get _plain => Padding(
    padding: EdgeInsets.symmetric(horizontal: widget.bleed ? mailSide : 0),
    child: PlainTextBody(text: widget.text),
  );

  @override
  Widget build(BuildContext context) {
    if (!ref.watch(htmlRenderingEnabledProvider) || !impl.htmlViewSupported()) {
      return _plain;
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
          _plain,
        ],
      );
    }
    final document = _document.hashCode;
    return MailZoom(
      sideways: _aside,
      builder: (context, zoom, {required busy, required handle}) =>
          LayoutBuilder(
            builder: (_, c) {
              final room = c.maxWidth.isFinite ? c.maxWidth : 600.0;
              final aside = widget.wide && room < wideMailWidth;
              // Bigger, it keeps its lines and gets wider than the page.
              // Smaller, it has more room for them, once the fingers are off.
              final width = busy && _width != null
                  ? _width!
                  : aside
                  ? wideMailWidth
                  : max(room, room / zoom);
              _width = width;
              final height =
                  _height ?? estimateHtmlHeight(widget.html, _text, width);
              final fits = width * zoom <= room + 0.5;
              return SingleChildScrollView(
                key: const Key('mail.aside'),
                controller: _aside,
                scrollDirection: Axis.horizontal,
                physics: fits ? const NeverScrollableScrollPhysics() : null,
                child: SizedBox(
                  width: width * zoom,
                  height: height * zoom,
                  child: ClipRRect(
                    // Without a sheet of its own it would lose the corner of
                    // its first letter.
                    borderRadius: widget.bleed || _background != '#ffffff'
                        ? BorderRadius.zero
                        : Corners.of(context, 12),
                    child: FittedBox(
                      fit: BoxFit.fill,
                      child: SizedBox(
                        width: width,
                        height: height,
                        child: impl.buildHtmlView(
                          _document,
                          background: _background,
                          width: width,
                          zoom: busy ? null : zoom,
                          pinch: handle,
                          onHeight: (h) => _measured(document, h),
                          onFailed: ({required noWebKit}) {
                            if (!mounted) return;
                            setState(() {
                              _failed = true;
                              _noWebKit = noWebKit;
                            });
                          },
                          aside: () =>
                              _aside.hasClients &&
                                  _aside.position.maxScrollExtent > 0
                              ? _aside.position
                              : null,
                          scroll: () => mounted
                              ? Scrollable.maybeOf(context)?.position
                              : null,
                        ),
                      ),
                    ),
                  ),
                ),
              );
            },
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
    return MailZoom(
      min: 0.7,
      max: 3,
      reflows: true,
      builder: (context, zoom, {required busy, required handle}) =>
          SelectableText.rich(
            TextSpan(
              text: highlight == null ? text : null,
              children: highlight,
            ),
            style: Theme.of(context).textTheme.bodyMedium
                ?.apply(fontSizeFactor: zoom),
          ),
    );
  }
}
