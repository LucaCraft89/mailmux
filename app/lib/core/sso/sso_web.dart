import 'package:web/web.dart' as web;

import '../api/models.dart';
import 'sso.dart';

const _login = 'mailmux.sso.login';
const _link = 'mailmux.sso.link';
const _prefix = '#sso?';

SsoReturn? _return;

void capture() {
  final hash = web.window.location.hash;
  if (!hash.startsWith(_prefix)) return;
  // The code must not stay in the address or the history.
  web.window.history.replaceState(null, '', web.window.location.pathname);
  final store = web.window.sessionStorage;
  final login = store.getItem(_login);
  final link = store.getItem(_link);
  store.removeItem(_login);
  store.removeItem(_link);
  final q = Uri.splitQueryString(hash.substring(_prefix.length));
  _return = SsoReturn(
    state: q['state'] ?? '',
    code: q['code'] ?? '',
    // Without a key it was started in another browser: the server refuses.
    key: link ?? login ?? '',
    link: link != null,
  );
}

SsoBrowser ssoBrowser() => const _WebSso();

class _WebSso implements SsoBrowser {
  const _WebSso();

  @override
  bool get supported => true;

  @override
  void leave(SsoStart start, {required bool link}) {
    final store = web.window.sessionStorage;
    store.removeItem(link ? _login : _link);
    store.setItem(link ? _link : _login, start.key);
    web.window.location.assign(start.url);
  }

  @override
  SsoReturn? takeReturn() {
    final r = _return;
    _return = null;
    return r;
  }
}
