import 'dart:io';

import 'package:flutter/widgets.dart';
import 'package:flutter_inappwebview/flutter_inappwebview.dart';
import 'package:url_launcher/url_launcher.dart';

/// flutter_inappwebview covers Android (System WebView) and Windows
/// (WebView2) with one API, and exposes `javaScriptEnabled: false` on both.
bool htmlViewSupported() =>
    Platform.isAndroid ||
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
}) {
  return InAppWebView(
    key: ValueKey(document.hashCode),
    initialData: InAppWebViewInitialData(
      data: document,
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
    onLoadStop: (controller, _) async {
      final height = await controller.getContentHeight();
      if (height != null && height > 0) onHeight(height.toDouble());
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
