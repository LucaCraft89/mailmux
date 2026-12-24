import 'package:web/web.dart' as web;

import 'assistant_link.dart';

const _key = 'mailmux.assistant';
const _prefix = '#assistant?';

void capture() {
  final hash = web.window.location.hash;
  if (!hash.startsWith(_prefix)) return;
  web.window.history.replaceState(null, '', web.window.location.pathname);
  web.window.sessionStorage.setItem(_key, hash.substring(_prefix.length));
}

AssistantLink assistantLink() => const _WebLink();

class _WebLink implements AssistantLink {
  const _WebLink();

  @override
  String? get pending => web.window.sessionStorage.getItem(_key);

  @override
  void done() => web.window.sessionStorage.removeItem(_key);

  @override
  void leave(String url) => web.window.location.assign(url);
}
