import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:url_launcher/url_launcher.dart';

import 'browser_login.dart';

void capture() {}

BrowserLogin browserLogin() =>
    Platform.isAndroid ? AndroidBrowserLogin() : DesktopBrowserLogin();
AppRequestLink appRequest() => const _NoRequest();

class _NoRequest implements AppRequestLink {
  const _NoRequest();
  @override
  AppRequest? get pending => null;
  @override
  void done() {}
  @override
  void leave(Uri to) => throw UnsupportedError('');
}

Future<void> _open(Uri page) async {
  try {
    if (await launchUrl(page, mode: LaunchMode.externalApplication)) return;
  } on PlatformException {
    // No browser.
  }
  throw const BrowserNotOpened();
}

/// The browser hands the code to a port of this computer that is open only
/// meanwhile.
class DesktopBrowserLogin implements BrowserLogin {
  DesktopBrowserLogin({this.open = _open});
  final Future<void> Function(Uri page) open;
  HttpServer? _server;

  @override
  bool get supported => true;

  @override
  Future<String?> ask(
    Uri Function(String to) page, {
    required String state,
    required DonePage done,
  }) async {
    cancel();
    final server = _server = await HttpServer.bind(
      InternetAddress.loopbackIPv4,
      0,
    );
    try {
      await open(page('${server.port}'));
      await for (final r in server) {
        final q = r.uri.queryParameters;
        final code = q['code'];
        // Other pages and programs can knock here too.
        final ours = r.method == 'GET' && q['state'] == state && code != null;
        r.response.statusCode = ours ? 200 : 404;
        r.response.headers
          ..contentType = ContentType.html
          ..set('cache-control', 'no-store')
          ..set('referrer-policy', 'no-referrer');
        if (ours) r.response.write(_page(done));
        await r.response.close();
        if (ours) return code;
      }
      return null;
    } finally {
      await server.close();
      if (_server == server) _server = null;
    }
  }

  @override
  void cancel() {
    _server?.close(force: true);
    _server = null;
  }

  @override
  Future<({String code, String state})?> takeReturn() async => null;
}

String _page(DonePage p) {
  final e = const HtmlEscape();
  return '<!doctype html><meta charset="utf-8">'
      '<meta name="viewport" content="width=device-width">'
      '<meta name="color-scheme" content="light dark">'
      '<title>Mailmux</title>'
      '<style>body{font:16px system-ui,sans-serif;text-align:center;'
      'margin:20vh 24px}h1{font-weight:400;font-size:28px}'
      '</style><h1>${e.convert(p.title)}</h1><p>${e.convert(p.text)}</p>'
      '<script>history.replaceState(null,"","/")</script>';
}

/// The browser opens an address that belongs to the app
/// (SignInReturnActivity.kt).
class AndroidBrowserLogin implements BrowserLogin {
  AndroidBrowserLogin({this.open = _open});
  final Future<void> Function(Uri page) open;
  static const _channel = MethodChannel('mailmux/sign_in');
  Completer<String?>? _waiting;

  @override
  bool get supported => true;

  @override
  Future<String?> ask(
    Uri Function(String to) page, {
    required String state,
    required DonePage done,
  }) async {
    cancel();
    await takeReturn();
    final waiting = _waiting = Completer<String?>();
    final listener = AppLifecycleListener(
      onResume: () async {
        final back = await takeReturn();
        if (back?.state == state && !waiting.isCompleted) {
          waiting.complete(back!.code);
        }
      },
    );
    try {
      await open(page('app'));
      return await waiting.future;
    } finally {
      listener.dispose();
    }
  }

  @override
  void cancel() {
    final w = _waiting;
    _waiting = null;
    if (w != null && !w.isCompleted) w.complete(null);
  }

  @override
  Future<({String code, String state})?> takeReturn() async {
    final String? back;
    try {
      back = await _channel.invokeMethod<String>('take');
    } on MissingPluginException {
      return null;
    }
    final q = back == null ? null : Uri.tryParse(back)?.queryParameters;
    final (code, state) = (q?['code'], q?['state']);
    return code == null || state == null ? null : (code: code, state: state);
  }
}
