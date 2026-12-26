import 'package:web/web.dart' as web;

String? defaultServerUrl() {
  final origin = web.window.location.origin;
  return origin.startsWith('http') ? origin : null;
}

String deviceName() {
  final ua = web.window.navigator.userAgent;
  final browser = ua.contains('Edg/')
      ? 'Edge'
      : ua.contains('Firefox/')
      ? 'Firefox'
      : ua.contains('Chrome/')
      ? 'Chrome'
      : ua.contains('Safari/')
      ? 'Safari'
      : 'browser';
  return 'Mailmux web ($browser)';
}

({String kind, String detail}) systemInfo() {
  final ua = web.window.navigator.userAgent;
  return (
    kind: ua.contains('Mobile') || ua.contains('Android')
        ? 'Browser on a phone'
        : 'Browser on a computer',
    detail: ua,
  );
}

String? appFile() => null;
