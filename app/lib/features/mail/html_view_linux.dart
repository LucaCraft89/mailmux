import 'dart:async';
import 'dart:convert';
import 'dart:math';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import 'html_document.dart' show MarkArea;

const _channel = MethodChannel('mailmux/mail_view');

typedef _Link = ({Rect area, Uri url});

/// A message as `linux/runner/mail_view.cc` drew it.
class _Picture {
  _Picture(this.strips, this.stripHeight, this.size, this.links, this.marks);
  final List<ui.Image> strips;
  final double stripHeight;
  final Size size;
  final List<_Link> links;
  final List<MarkArea> marks;

  void dispose() {
    for (final i in strips) {
      i.dispose();
    }
  }
}

/// One message is drawn at a time.
Future<void> _last = Future.value();

Future<_Picture> _draw(String document, double width, double scale) {
  final job = _last.then((_) async {
    final m = (await _channel.invokeMapMethod<String, Object?>('render', {
      'html': document,
      'width': width,
      'scale': scale,
    }))!;
    final w = m['width']! as int;
    final h = m['height']! as int;
    final strip = m['strip']! as int;
    final used = m['scale']! as double;
    final strips = <ui.Image>[];
    for (final (i, bytes) in (m['strips']! as List).indexed) {
      final done = Completer<ui.Image>();
      ui.decodeImageFromPixels(
        bytes as Uint8List,
        w,
        (h - i * strip).clamp(1, strip),
        ui.PixelFormat.bgra8888,
        done.complete,
      );
      strips.add(await done.future);
    }
    final page = jsonDecode(m['links']! as String) as Map<String, Object?>;
    double d(Object? v) => (v! as num).toDouble();
    return _Picture(
      strips,
      strip / used,
      Size(w / used, h / used),
      [
        for (final l in (page['links']! as List).cast<List<Object?>>())
          if (Uri.tryParse(l[4]! as String) case final url?)
            (area: Rect.fromLTWH(d(l[0]), d(l[1]), d(l[2]), d(l[3])), url: url),
      ],
      [
        for (final m in (page['marks']! as List).cast<List<Object?>>())
          (
            n: m[0]! as int,
            area: Rect.fromLTWH(d(m[1]), d(m[2]), d(m[3]), d(m[4])),
          ),
      ],
    );
  });
  _last = job.then((_) {}, onError: (_) {});
  return job;
}

/// Shows [document] as a picture with links that work. [onFailed] is
/// told when it cannot be drawn.
class LinuxHtmlView extends StatefulWidget {
  const LinuxHtmlView({
    super.key,
    required this.document,
    required this.background,
    required this.onHeight,
    required this.onFailed,
    this.onMarks,
    this.zoom,
  });
  final String document;
  final Color background;
  final void Function(double height) onHeight;
  final void Function({required bool noWebKit}) onFailed;
  final void Function(List<MarkArea> marks)? onMarks;

  /// How much bigger it shows than it is laid out, null while that changes.
  final double? zoom;

  @override
  State<LinuxHtmlView> createState() => _LinuxHtmlViewState();
}

class _LinuxHtmlViewState extends State<LinuxHtmlView> {
  _Picture? _picture;
  (String, double, double)? _asked;
  Timer? _soon;
  double _zoom = 1;

  @override
  void dispose() {
    _soon?.cancel();
    _picture?.dispose();
    super.dispose();
  }

  void _ask(double width, double scale) {
    final want = (widget.document, width, scale);
    if (_asked == want || width < 1) return;
    final first = _asked == null;
    _asked = want;
    _soon?.cancel();
    // While the window is being resized, only the last width counts.
    _soon = Timer(
      first ? Duration.zero : const Duration(milliseconds: 200),
      () async {
        try {
          final p = await _draw(want.$1, want.$2, want.$3);
          if (!mounted || _asked != want) return p.dispose();
          final old = _picture;
          setState(() => _picture = p);
          old?.dispose();
          widget.onHeight(p.size.height);
          widget.onMarks?.call(p.marks);
        } on PlatformException catch (e) {
          debugPrint('message not drawn: $e');
          if (mounted && _asked == want && _picture == null) {
            widget.onFailed(noWebKit: e.code == 'no_webkit');
          }
        }
      },
    );
  }

  Future<void> _menu(Offset at, Uri url) async {
    final l = context.l10n;
    final toasts = context.toasts;
    final copy = await showMenu<bool>(
      context: context,
      position: RelativeRect.fromLTRB(at.dx, at.dy, at.dx, at.dy),
      items: [PopupMenuItem(value: true, child: Text(l.copyLink))],
    );
    if (copy != true) return;
    await Clipboard.setData(ClipboardData(text: url.toString()));
    toasts.show(l.copied);
  }

  @override
  Widget build(BuildContext context) {
    // Bigger, it is drawn anew with more detail.
    _zoom = max(1, widget.zoom ?? _zoom);
    final scale = MediaQuery.devicePixelRatioOf(context) * _zoom;
    return LayoutBuilder(
      builder: (context, c) {
        _ask(c.maxWidth.floorToDouble(), scale);
        final p = _picture;
        return ColoredBox(
          color: widget.background,
          child: p == null
              ? const SizedBox.expand()
              : Stack(
                  children: [
                    for (final (i, image) in p.strips.indexed)
                      Positioned(
                        left: 0,
                        top: i * p.stripHeight,
                        width: p.size.width,
                        child: RawImage(
                          image: image,
                          width: p.size.width,
                          fit: BoxFit.fitWidth,
                          filterQuality: FilterQuality.medium,
                        ),
                      ),
                    for (final link in p.links)
                      Positioned.fromRect(
                        rect: link.area,
                        child: Semantics(
                          link: true,
                          linkUrl: link.url,
                          child: MouseRegion(
                            cursor: SystemMouseCursors.click,
                            child: GestureDetector(
                              behavior: HitTestBehavior.opaque,
                              onTap: () => launchUrl(
                                link.url,
                                mode: LaunchMode.externalApplication,
                              ),
                              onSecondaryTapUp: (d) =>
                                  _menu(d.globalPosition, link.url),
                            ),
                          ),
                        ),
                      ),
                  ],
                ),
        );
      },
    );
  }
}
