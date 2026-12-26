import 'dart:async';
import 'dart:convert';

import 'package:http/http.dart' as http;

import 'sse_client.dart';

SseClient createSseClient() => IoSseClient();

/// Streams `GET url` with `http` and parses the body incrementally.
class IoSseClient implements SseClient {
  IoSseClient({http.Client Function()? clientFactory})
    : _factory = clientFactory ?? http.Client.new;
  final http.Client Function() _factory;

  @override
  Stream<SseFrame> connect(Uri url) {
    late StreamController<SseFrame> ctrl;
    http.Client? client;
    StreamSubscription<String>? sub;

    Future<void> start() async {
      client = _factory();
      try {
        final req = http.Request('GET', url)
          ..headers['Accept'] = 'text/event-stream'
          ..headers['Cache-Control'] = 'no-cache';
        // The server answers at once, and shows life every 15 seconds.
        final res = await client!
            .send(req)
            .timeout(const Duration(seconds: 25));
        if (res.statusCode != 200) {
          ctrl.addError(StateError('SSE HTTP ${res.statusCode}'));
          await ctrl.close();
          return;
        }
        ctrl.add(const SseOpen());
        final parser = SseParser();
        sub = res.stream
            .transform(utf8.decoder)
            .listen(
              (chunk) {
                for (final f in parser.add(chunk)) {
                  ctrl.add(f);
                }
              },
              onError: (Object e) {
                ctrl.addError(e);
                ctrl.close();
              },
              onDone: ctrl.close,
              cancelOnError: true,
            );
      } catch (e) {
        if (!ctrl.isClosed) {
          ctrl.addError(e);
          await ctrl.close();
        }
      }
    }

    ctrl = StreamController<SseFrame>(
      onListen: start,
      onCancel: () async {
        await sub?.cancel();
        client?.close();
      },
    );
    return ctrl.stream;
  }
}
