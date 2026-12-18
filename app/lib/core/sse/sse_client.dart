import 'sse_client_io.dart'
    if (dart.library.js_interop) 'sse_client_web.dart'
    as impl;

/// One frame of a server-sent event stream.
sealed class SseFrame {
  const SseFrame();
}

/// The connection is established.
class SseOpen extends SseFrame {
  const SseOpen();
}

/// A complete event (`data:` lines joined with `\n`).
class SseMessage extends SseFrame {
  const SseMessage(this.data, {this.event = 'message', this.id});
  final String data;
  final String event;
  final String? id;
}

/// A comment line (`: ...`), used by the server as keep-alive. Only native
/// clients can see these; browsers' EventSource hides them.
class SseHeartbeat extends SseFrame {
  const SseHeartbeat();
}

/// Minimal SSE client. [connect] returns a single-subscription stream that
/// ends (done or error) when the connection drops; reconnection policy is
/// the caller's job so it can apply its own backoff.
abstract class SseClient {
  Stream<SseFrame> connect(Uri url);

  factory SseClient.platform() => impl.createSseClient();
}

/// Incremental parser for the `text/event-stream` format (WHATWG HTML §9.2).
class SseParser {
  final _data = StringBuffer();
  var _hasData = false;
  String _event = '';
  String? _id;
  String _buffer = '';

  /// Feeds decoded text; returns the frames completed by it.
  List<SseFrame> add(String chunk) {
    final out = <SseFrame>[];
    _buffer += chunk;
    while (true) {
      final idx = _indexOfNewline(_buffer);
      if (idx < 0) break;
      final line = _buffer.substring(0, idx);
      var skip = 1;
      if (_buffer.codeUnitAt(idx) == 13 &&
          idx + 1 < _buffer.length &&
          _buffer.codeUnitAt(idx + 1) == 10) {
        skip = 2;
      } else if (_buffer.codeUnitAt(idx) == 13 && idx + 1 == _buffer.length) {
        // A lone CR at the end could be the first half of CRLF: wait.
        break;
      }
      _buffer = _buffer.substring(idx + skip);
      final f = _line(line);
      if (f != null) out.add(f);
    }
    return out;
  }

  static int _indexOfNewline(String s) {
    for (var i = 0; i < s.length; i++) {
      final c = s.codeUnitAt(i);
      if (c == 10 || c == 13) return i;
    }
    return -1;
  }

  SseFrame? _line(String line) {
    if (line.isEmpty) {
      if (!_hasData) {
        _event = '';
        return null;
      }
      final msg = SseMessage(
        _data.toString(),
        event: _event.isEmpty ? 'message' : _event,
        id: _id,
      );
      _data.clear();
      _hasData = false;
      _event = '';
      return msg;
    }
    if (line.startsWith(':')) return const SseHeartbeat();
    final colon = line.indexOf(':');
    final field = colon < 0 ? line : line.substring(0, colon);
    var value = colon < 0 ? '' : line.substring(colon + 1);
    if (value.startsWith(' ')) value = value.substring(1);
    switch (field) {
      case 'data':
        if (_hasData) _data.write('\n');
        _data.write(value);
        _hasData = true;
      case 'event':
        _event = value;
      case 'id':
        _id = value;
    }
    return null;
  }
}
