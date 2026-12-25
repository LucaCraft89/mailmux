import 'package:web/web.dart' as web;

import 'browser_login.dart';

const _key = 'mailmux.app';
const _prefix = '#app?';

void capture() {
  final hash = web.window.location.hash;
  if (!hash.startsWith(_prefix)) return;
  web.window.history.replaceState(null, '', web.window.location.pathname);
  web.window.sessionStorage.setItem(_key, hash.substring(_prefix.length));
}

BrowserLogin browserLogin() => const _NoBrowserLogin();
AppRequestLink appRequest() => const _WebRequest();

class _NoBrowserLogin implements BrowserLogin {
  const _NoBrowserLogin();
  @override
  bool get supported => false;
  @override
  Future<String?> ask(
    Uri Function(String to) page, {
    required String state,
    required DonePage done,
  }) => throw UnsupportedError('');
  @override
  void cancel() {}
  @override
  Future<({String code, String state})?> takeReturn() async => null;
}

class _WebRequest implements AppRequestLink {
  const _WebRequest();

  @override
  AppRequest? get pending {
    final q = web.window.sessionStorage.getItem(_key);
    return q == null ? null : AppRequest.parse(q);
  }

  @override
  void done() => web.window.sessionStorage.removeItem(_key);

  @override
  void leave(Uri to) => web.window.location.assign(to.toString());
}
