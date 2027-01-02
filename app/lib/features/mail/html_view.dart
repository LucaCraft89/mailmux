import 'dart:async';
import 'dart:math';

import 'package:flutter/foundation.dart' show listEquals;
import 'package:flutter/rendering.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/providers.dart';
import '../../core/util/find_text.dart';
import '../../l10n/l10n.dart';
import 'find_bar.dart' show FindAt;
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
    this.needles = const [],
    this.at,
  });
  final String html;
  final String text;

  /// Plain mail stands on the app's background, in its colours.
  final bool themed;

  /// From edge to edge: the mail keeps its own distance to them.
  final bool bleed;

  /// As on a computer, to be moved sideways.
  final bool wide;

  /// Words to mark, and the match to scroll to.
  final List<String> needles;
  final FindAt? at;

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
  List<MarkArea> _marks = const [];
  final _page = GlobalKey();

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
    _marks = const [];
    final html = markInHtml(
      widget.html,
      findInHtml(widget.html, widget.needles),
    );
    final fonts =
        ref.read(googleSansProvider).value?.mailStyle(widget.html) ?? '';
    final plain = widget.themed
        ? inThemeColors(html, background: cs.surface, text: cs.onSurface)
        : null;
    // On a dark screen a white page is too bright: its colours change too.
    final dim =
        plain == null && widget.themed && cs.brightness == Brightness.dark;
    if (dim) {
      _background = cssColor(cs.surface);
      _document = buildSandboxedDocument(
        inDarkColors(html, background: cs.surface, text: cs.onSurface),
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
        ? buildSandboxedDocument(html, fit: !widget.wide, fonts: fonts)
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
    if (old.at != widget.at) _show();
    if (old.html == widget.html &&
        listEquals(old.needles, widget.needles) &&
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

  void _marked(int document, List<MarkArea> marks) {
    if (!mounted || document != _document.hashCode) return;
    setState(() => _marks = marks);
    _show();
  }

  Iterable<Rect> get _current => [
    for (final m in _marks)
      if (m.n == widget.at?.n) m.area,
  ];

  /// Scrolls to the match looked at.
  void _show() => scrollToMatch(widget.at, () {
    final areas = _current;
    final page = _page.currentContext?.findRenderObject();
    return page == null || areas.isEmpty ? null : (page, areas.first);
  }, mounted: () => mounted);

  Widget get _plain => Padding(
    padding: EdgeInsets.symmetric(horizontal: widget.bleed ? mailSide : 0),
    child: PlainTextBody(
      text: widget.text,
      needles: widget.needles,
      at: widget.at,
    ),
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
              // In a box that must be higher than the mail, the mail keeps its
              // own height: FittedBox would stretch it.
              return Align(
                alignment: Alignment.topLeft,
                heightFactor: 1,
                child: SingleChildScrollView(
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
                          key: _page,
                          child: _under(
                            impl.buildHtmlView(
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
                              onMarks: (m) => _marked(document, m),
                            ),
                          ),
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

  /// A frame around the match looked at, over [mail].
  Widget _under(Widget mail) => Stack(
    fit: StackFit.expand,
    children: [
      mail,
      for (final r in _current)
        Positioned.fromRect(
          rect: r.inflate(2),
          child: IgnorePointer(
            child: DecoratedBox(
              key: const Key('mail.match'),
              decoration: BoxDecoration(
                color: const Color(0x66FF6D00),
                border: Border.all(color: const Color(0xFFE65100), width: 2),
                borderRadius: BorderRadius.circular(4),
              ),
            ),
          ),
        ),
    ],
  );
}

/// Brings the match [at] into view, once for each time the user goes to one.
/// [where] tells its place in what shows it, or null while that is not known.
void scrollToMatch(
  FindAt? at,
  (RenderObject, Rect)? Function() where, {
  required bool Function() mounted,
}) {
  if (at == null) return;
  void go() {
    if (!mounted()) return;
    if (where() case (final page, final area)) {
      page.showOnScreen(
        rect: Rect.fromLTRB(
          area.left - 8,
          area.top - 80,
          area.right + 8,
          area.bottom + 80,
        ),
        duration: const Duration(milliseconds: 150),
      );
    }
  }

  WidgetsBinding.instance.addPostFrameCallback((_) {
    if (!mounted() || where() == null || !at.take(at.step)) return;
    go();
    // A message that was just unfolded has grown since.
    Timer(const Duration(milliseconds: 400), go);
  });
}

class PlainTextBody extends StatefulWidget {
  const PlainTextBody({
    super.key,
    required this.text,
    this.needles = const [],
    this.at,
  });
  final String text;

  /// Words to mark, and the match to scroll to.
  final List<String> needles;
  final FindAt? at;

  @override
  State<PlainTextBody> createState() => _PlainTextBodyState();
}

class _PlainTextBodyState extends State<PlainTextBody> {
  late List<Found> _found = findInText(widget.text, widget.needles);

  @override
  void initState() {
    super.initState();
    _show();
  }

  @override
  void didUpdateWidget(PlainTextBody old) {
    super.didUpdateWidget(old);
    if (old.text != widget.text || !listEquals(old.needles, widget.needles)) {
      _found = findInText(widget.text, widget.needles);
    }
    if (old.at != widget.at) _show();
  }

  void _show() => scrollToMatch(widget.at, () {
    RenderEditable? text;
    void look(RenderObject o) =>
        o is RenderEditable ? text = o : o.visitChildren(look);
    look(context.findRenderObject()!);
    final f = _found.where((f) => f.n == widget.at?.n).firstOrNull;
    if (f == null) return null;
    final boxes = text?.getBoxesForSelection(
      TextSelection(baseOffset: f.start, extentOffset: f.end),
    );
    return boxes == null || boxes.isEmpty
        ? null
        : (text!, boxes.first.toRect());
  }, mounted: () => mounted);

  List<TextSpan> _spans(ColorScheme cs) {
    final t = widget.text;
    final spans = <TextSpan>[];
    var last = 0;
    for (final f in _found) {
      final here = f.n == widget.at?.n;
      spans
        ..add(TextSpan(text: t.substring(last, f.start)))
        ..add(
          TextSpan(
            text: t.substring(f.start, f.end),
            style: TextStyle(
              backgroundColor: here ? cs.primary : cs.tertiaryContainer,
              color: here ? cs.onPrimary : cs.onTertiaryContainer,
            ),
          ),
        );
      last = f.end;
    }
    return spans..add(TextSpan(text: t.substring(last)));
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return MailZoom(
      min: 0.7,
      max: 3,
      reflows: true,
      builder: (context, zoom, {required busy, required handle}) =>
          SelectableText.rich(
            TextSpan(
              text: _found.isEmpty ? widget.text : null,
              children: _found.isEmpty ? null : _spans(theme.colorScheme),
            ),
            style: theme.textTheme.bodyMedium?.apply(fontSizeFactor: zoom),
          ),
    );
  }
}
