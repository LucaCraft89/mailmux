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

String? appFile() => null;
