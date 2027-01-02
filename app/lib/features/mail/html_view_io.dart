import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_inappwebview/flutter_inappwebview.dart';
import 'package:url_launcher/url_launcher.dart';

import 'html_document.dart' show MarkArea;
import 'html_view_linux.dart';
import 'mail_zoom.dart';

/// flutter_inappwebview covers Android (System WebView) and Windows
/// (WebView2) with one API, and exposes `javaScriptEnabled: false` on both.
/// Linux draws a picture with WebKitGTK.
bool htmlViewSupported() =>
    Platform.isAndroid ||
    Platform.isLinux ||
    Platform.isWindows ||
    Platform.isIOS ||
    Platform.isMacOS;

bool get canPrint => defaultTargetPlatform == TargetPlatform.android;

/// Opens Android's print window, which also saves as PDF. False when it
/// could not.
Future<bool> printDocument(String document, String name) async {
  try {
    return await const MethodChannel(
          'mailmux/print',
        ).invokeMethod<bool>('print', {'document': document, 'name': name}) ??
        false;
  } on Exception {
    return false;
  }
}

/// The view gets no touches that scroll: the page around it takes them.
/// It is drawn [zoom] times as big, null while that changes. A view that
/// keeps the fingers to itself tells [pinch] of them.
Widget buildHtmlView(
  String document, {
  required String background,
  required double width,
  required void Function(double height) onHeight,
  required ScrollPosition? Function() scroll,
  ScrollPosition? Function()? aside,
  required void Function({required bool noWebKit}) onFailed,
  double? zoom,
  ZoomHandle? pinch,
  void Function(List<MarkArea> marks)? onMarks,
}) {
  if (Platform.isLinux) {
    return LinuxHtmlView(
      document: document,
      background: Color(
        0xFF000000 | int.parse(background.substring(1), radix: 16),
      ),
      onHeight: onHeight,
      onFailed: onFailed,
      onMarks: onMarks,
      zoom: zoom,
    );
  }
  return _WebView(
    key: ValueKey(document.hashCode),
    document: document,
    width: width,
    onHeight: onHeight,
    onFailed: onFailed,
    onMarks: onMarks,
  );
}

/// Shrinks what is wider than the view, down to a third, and answers with the
/// height that the message then takes, and where the marks are. Older web
/// views give places within a smaller page as if it were not.
const _fit = '''
(function () {
  var root = document.documentElement, body = document.body, zoom = 1;
  // Windows would take the room of a scroll bar from a page that is still
  // taller than its view.
  root.style.scrollbarWidth = 'none';
  body.style.zoom = 1;
  if (root.dataset.fit) root.classList.add('fit');
  if (root.scrollWidth > root.clientWidth) root.classList.remove('fit');
  for (var i = 0; i < 4 && root.scrollWidth > root.clientWidth && zoom > 0.34; i++) {
    zoom = Math.max(0.34, zoom * root.clientWidth / (root.scrollWidth + 1));
    body.style.zoom = zoom;
  }
  var by = body.getBoundingClientRect().width * zoom > root.clientWidth * 0.98 ? zoom : 1;
  var marks = Array.prototype.map.call(document.querySelectorAll('mark[data-f]'), function (e) {
    var r = e.getBoundingClientRect();
    return [e.dataset.f, r.x * by, r.y * by, r.width * by, r.height * by].join(',');
  });
  return root.clientWidth + ' ' + Math.ceil(root.getBoundingClientRect().height) + ' ' + marks.join(';');
})()
''';

class _WebView extends StatefulWidget {
  const _WebView({
    super.key,
    required this.document,
    required this.width,
    required this.onHeight,
    required this.onFailed,
    this.onMarks,
  });
  final String document;
  final double width;
  final void Function(double height) onHeight;
  final void Function({required bool noWebKit}) onFailed;
  final void Function(List<MarkArea> marks)? onMarks;

  @override
  State<_WebView> createState() => _WebViewState();
}

class _WebViewState extends State<_WebView> {
  int _losses = 0;
  int _runs = 0;
  bool _loaded = false;
  InAppWebViewController? _controller;

  @override
  void didUpdateWidget(_WebView old) {
    super.didUpdateWidget(old);
    final controller = _controller;
    if (old.width != widget.width && _loaded && controller != null) {
      unawaited(_measure(controller, _losses));
    }
  }

  /// The process that draws is gone: Android ends it when memory is short,
  /// and would end the app as well if nobody took notice. A page that
  /// [crashed] is not tried again: the view it was in is still being cleared
  /// away then, and nobody takes notice there.
  void _lost({required bool crashed}) {
    if (!mounted) return;
    if (crashed || !_loaded || _losses == 3) {
      return widget.onFailed(noWebKit: false);
    }
    setState(() {
      _losses++;
      _loaded = false;
    });
  }

  /// The page is laid out some time after it was loaded or got another width.
  Future<void> _measure(InAppWebViewController controller, int losses) async {
    final width = widget.width;
    final run = ++_runs;
    bool current() =>
        mounted && losses == _losses && run == _runs && width == widget.width;
    double? height;
    double? last;
    var marks = const <MarkArea>[];
    // What the app runs itself works on Windows although the scripts of the
    // page are off. Android needs them on: the message is read by then, and
    // its policy allows none.
    if (Platform.isAndroid) await _scripts(controller, on: true);
    try {
      for (var i = 0; i < 50 && height == null && current(); i++) {
        final got = await controller.evaluateJavascript(source: _fit);
        final answer = '$got'.replaceAll('"', '').split(' ');
        final parts = answer.take(2).map(double.tryParse).toList();
        if (parts case [final laidOut?, final h?] when h > 0) {
          last = h;
          marks = answer.length > 2 ? _marks(answer[2]) : const [];
          if ((laidOut - width).abs() <= 2) height = h;
        }
        if (height == null) {
          await Future<void>.delayed(const Duration(milliseconds: 100));
        }
      }
    } finally {
      // A later run needs them, and turns them off itself.
      if (Platform.isAndroid && mounted && losses == _losses && run == _runs) {
        await _scripts(controller, on: false);
      }
    }
    if (!current()) return;
    height ??= last;
    // Windows does not have this one.
    if (height == null && !Platform.isWindows) {
      height = (await controller.getContentHeight())?.toDouble();
    }
    if (height != null && height > 0 && current()) {
      widget.onHeight(height);
      widget.onMarks?.call(marks);
    }
  }

  static List<MarkArea> _marks(String s) => [
    for (final m in s.split(';'))
      if (m.split(',').map(double.tryParse).toList() case [
        final n?,
        final x?,
        final y?,
        final w?,
        final h?,
      ])
        (n: n.toInt(), area: Rect.fromLTWH(x, y, w, h)),
  ];

  Future<void> _scripts(InAppWebViewController c, {required bool on}) =>
      c.setSettings(settings: _settings..javaScriptEnabled = on);

  final _settings = InAppWebViewSettings(
    javaScriptEnabled: false,
    javaScriptCanOpenWindowsAutomatically: false,
    blockNetworkLoads: true, // Android: no remote fetches at all
    allowFileAccess: false,
    allowContentAccess: false,
    geolocationEnabled: false,
    supportZoom: true,
    transparentBackground: false,
    disableContextMenu: false,
    useShouldOverrideUrlLoading: true,
    incognito: true,
    cacheEnabled: false,
    thirdPartyCookiesEnabled: false,
    verticalScrollBarEnabled: false,
    horizontalScrollBarEnabled: false,
    // The page around it scrolls.
    overScrollMode: OverScrollMode.NEVER,
  );

  @override
  Widget build(BuildContext context) => InAppWebView(
    key: ValueKey(_losses),
    initialData: InAppWebViewInitialData(
      data: widget.document,
      mimeType: 'text/html',
      encoding: 'utf-8',
    ),
    initialSettings: _settings,
    onRenderProcessGone: (_, detail) => _lost(crashed: detail.didCrash),
    onLoadStop: (controller, _) {
      _loaded = true;
      _controller = controller;
      _measure(controller, _losses);
    },
    shouldOverrideUrlLoading: (controller, action) async {
      final url = action.request.url;
      if (url == null) return NavigationActionPolicy.CANCEL;
      final scheme = url.scheme;
      if (scheme == 'about' || scheme == 'data') {
        return NavigationActionPolicy.ALLOW;
      }
      // Links open in the system browser, never inside the mail view.
      if (scheme == 'http' || scheme == 'https' || scheme == 'mailto') {
        await launchUrl(
          Uri.parse(url.toString()),
          mode: LaunchMode.externalApplication,
        );
      }
      return NavigationActionPolicy.CANCEL;
    },
  );
}
