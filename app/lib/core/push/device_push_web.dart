import 'dart:js_interop';
import 'dart:js_interop_unsafe';

import 'package:web/web.dart' as web;

import '../api/api_client.dart';
import '../api/api_error.dart';
import '../api/models.dart';
import 'device_push.dart';
import 'push_messages.dart';

DevicePush createDevicePush() => WebDevicePush();

Future<bool> initPushBeforeRunApp(List<String> args) async => false;

/// Web Push through `web/push_sw.js`.
///
/// `web/flutter_bootstrap.js` registers the worker at the app's base path (`/`
/// when the server serves the app at its root); it also starts the app
/// without the server, so turning notifications off leaves it in place.
/// It must be same-origin: the server's CSP allows scripts from 'self' only.
/// `web/flutter_bootstrap.js` stops Flutter's own (deprecated) service worker
/// from taking over the same scope.
class WebDevicePush implements DevicePush {
  static const workerFile = 'push_sw.js';

  /// Base path of the app, e.g. `/` or `/mailmux/`.
  String get _scope => Uri.parse(web.document.baseURI).path;

  String get _workerUrl =>
      Uri.parse(web.document.baseURI).resolve(workerFile).toString();

  web.ServiceWorkerContainer get _sw => web.window.navigator.serviceWorker;

  @override
  bool get isSupported {
    try {
      return web.window.isSecureContext &&
          web.window.navigator.has('serviceWorker') &&
          web.window.has('PushManager') &&
          web.window.has('Notification');
    } catch (_) {
      return false;
    }
  }

  Future<web.ServiceWorkerRegistration?> _registration() async {
    final r = await _sw.getRegistration(_scope).toDart;
    if (r == null) return null;
    // Only our worker counts (not a stale Flutter service worker).
    final script =
        r.active?.scriptURL ?? r.waiting?.scriptURL ?? r.installing?.scriptURL;
    if (script == null || !script.endsWith(workerFile)) return null;
    return r;
  }

  @override
  Future<bool> isEnabled() async {
    if (!isSupported || web.Notification.permission != 'granted') return false;
    final r = await _registration();
    if (r == null) return false;
    return await r.pushManager.getSubscription().toDart != null;
  }

  @override
  Future<void> enable(MailmuxApi api, {ChoosePushApp? choose}) async {
    if (!isSupported) {
      throw const PushSetupException(PushFailure.unsupported);
    }
    final permission =
        (await web.Notification.requestPermission().toDart).toDart;
    if (permission != 'granted') {
      throw const PushSetupException(PushFailure.permissionDenied);
    }
    final String vapid;
    try {
      vapid = await api.pushVapidKey();
    } on NotFoundException {
      throw const PushSetupException(PushFailure.unsupported, 'server');
    }
    final web.PushSubscription sub;
    try {
      await _sw
          .register(_workerUrl.toJS, web.RegistrationOptions(scope: _scope))
          .toDart;
      // pushManager.subscribe needs an active worker.
      final reg = await _sw.ready.toDart;
      final existing = await reg.pushManager.getSubscription().toDart;
      sub =
          existing ??
          await reg.pushManager
              .subscribe(
                web.PushSubscriptionOptionsInit(
                  userVisibleOnly: true,
                  applicationServerKey: base64UrlDecodeLoose(vapid).toJS,
                ),
              )
              .toDart;
    } catch (e) {
      if (e is ApiException) rethrow;
      throw PushSetupException(PushFailure.failed, e.toString());
    }
    final p256dh = sub.getKey('p256dh');
    final auth = sub.getKey('auth');
    if (p256dh == null || auth == null) {
      throw const PushSetupException(PushFailure.failed, 'no keys');
    }
    await api.subscribePush(
      PushSubscriptionRequest(
        kind: PushKind.webpush,
        endpoint: sub.endpoint,
        p256dh: base64UrlNoPad(p256dh.toDart.asUint8List()),
        auth: base64UrlNoPad(auth.toDart.asUint8List()),
        deviceName: describeUserAgent(web.window.navigator.userAgent),
      ),
    );
  }

  @override
  Future<void> disable(MailmuxApi api) async {
    if (!isSupported) return;
    final r = await _registration();
    if (r == null) return;
    final sub = await r.pushManager.getSubscription().toDart;
    if (sub == null) return;
    final endpoint = sub.endpoint;
    await sub.unsubscribe().toDart;
    await api.unsubscribePush(endpoint);
  }
}

Future<void> tidyMailNotices(MailmuxApi api) async {}
