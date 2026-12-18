import 'dart:async';
import 'dart:js_interop';

import 'package:web/web.dart' as web;

import 'sse_client.dart';

SseClient createSseClient() => WebSseClient();

/// Uses the browser's EventSource. Its built-in auto-reconnect is disabled by
/// closing on the first error, so the caller's backoff decides.
class WebSseClient implements SseClient {
  @override
  Stream<SseFrame> connect(Uri url) {
    late StreamController<SseFrame> ctrl;
    web.EventSource? es;

    ctrl = StreamController<SseFrame>(
      onListen: () {
        es = web.EventSource(url.toString());
        es!.onopen = ((web.Event _) => ctrl.add(const SseOpen())).toJS;
        es!.onmessage = ((web.MessageEvent e) {
          final d = e.data;
          ctrl.add(
            SseMessage(
              d.isA<JSString>() ? (d as JSString).toDart : '',
              id: e.lastEventId,
            ),
          );
        }).toJS;
        es!.onerror = ((web.Event _) {
          es?.close();
          if (!ctrl.isClosed) {
            ctrl.addError(StateError('EventSource error'));
            ctrl.close();
          }
        }).toJS;
      },
      onCancel: () => es?.close(),
    );
    return ctrl.stream;
  }
}
