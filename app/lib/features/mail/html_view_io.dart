import 'dart:io';

import 'package:flutter/widgets.dart';
import 'package:flutter_inappwebview/flutter_inappwebview.dart';
import 'package:url_launcher/url_launcher.dart';

import 'html_view_linux.dart';

/// flutter_inappwebview covers Android (System WebView) and Windows
/// (WebView2) with one API, and exposes `javaScriptEnabled: false` on both.
/// Linux draws a picture with WebKitGTK.
bool htmlViewSupported() =>
    Platform.isAndroid ||
    Platform.isLinux ||
    Platform.isWindows ||
    Platform.isIOS ||
    Platform.isMacOS;

const canPrint = false;

void printDocument(String document) {}

/// The view gets no touches that scroll: the page around it takes them.
Widget buildHtmlView(
  String document, {
  required String background,
  required void Function(double height) onHeight,
  required ScrollPosition? Function() scroll,
  required void Function({required bool noWebKit}) onFailed,
}) {
  if (Platform.isLinux) {
    return LinuxHtmlView(
      document: document,
      background: Color(
        0xFF000000 | int.parse(background.substring(1), radix: 16),
      ),
      onHeight: onHeight,
      onFailed: onFailed,
    );
  }
  return _WebView(
    key: ValueKey(document.hashCode),
    document: document,
    onHeight: onHeight,
    onFailed: onFailed,
  );
}

class _WebView extends StatefulWidget {
  const _WebView({
    super.key,
    required this.document,
    required this.onHeight,
    required this.onFailed,
  });
  final String document;
  final void Function(double height) onHeight;
  final void Function({required bool noWebKit}) onFailed;

  @override
  State<_WebView> createState() => _WebViewState();
}

class _WebViewState extends State<_WebView> {
  int _losses = 0;
  bool _loaded = false;

  /// The process that draws is gone: Android ends it when memory is short,
  /// and would end the app as well if nobody took notice.
  void _lost() {
    if (!mounted) return;
    if (!_loaded || _losses == 3) return widget.onFailed(noWebKit: false);
    setState(() {
      _losses++;
      _loaded = false;
    });
  }

  /// Android knows the height only once the page is laid out, which can be
  /// after it was loaded.
  Future<void> _measure(InAppWebViewController controller, int losses) async {
    for (var i = 0; i < 50 && mounted && losses == _losses; i++) {
      // The Windows plugin has no getContentHeight. What the app runs itself
      // works although the scripts of the page are off.
      final height = Platform.isWindows
          ? await controller.evaluateJavascript(
              source: 'document.documentElement.scrollHeight',
            )
          : await controller.getContentHeight();
      if (!mounted || losses != _losses) return;
      if (height is num && height > 0) {
        return widget.onHeight(height.toDouble());
      }
      await Future<void>.delayed(const Duration(milliseconds: 100));
    }
  }

  @override
  Widget build(BuildContext context) => InAppWebView(
    key: ValueKey(_losses),
    initialData: InAppWebViewInitialData(
      data: widget.document,
      mimeType: 'text/html',
      encoding: 'utf-8',
    ),
    initialSettings: InAppWebViewSettings(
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
    ),
    onRenderProcessGone: (_, _) => _lost(),
    onLoadStop: (controller, _) {
      _loaded = true;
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
