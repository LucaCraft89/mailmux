import 'dart:typed_data';

/// A message of a mail file and where it ends there. [bytes] is null for one
/// that is too large.
typedef FiledMail = ({Uint8List? bytes, int end});

const _lf = 10, _cr = 13;

/// Takes a file apart without having it in memory as a whole: an mbox file
/// into its messages, each with its `From ` line; any other file is one
/// message.
Stream<FiledMail> splitMail(
  Future<Uint8List> Function(int start, int end) read,
  int size, {
  int max = 50 * 1000 * 1000,
  int piece = 4 << 20,
}) async* {
  var buf = Uint8List(0);
  var at = 0; // how much of the file was read
  var from = 0; // where the search goes on in [buf]
  var tooLarge = false;
  bool? mbox;
  while (at < size) {
    final end = at + piece < size ? at + piece : size;
    final next = await read(at, end);
    if (next.isEmpty) break;
    at += next.length;
    buf =
        (BytesBuilder(copy: false)
              ..add(buf)
              ..add(next))
            .takeBytes();
    final last = at >= size;
    if (mbox == null) {
      mbox = _separator(buf, 0, last);
      if (mbox == null) continue;
    }
    var start = 0;
    if (mbox) {
      var i = from;
      for (; i < buf.length; i++) {
        // The first line, or the one after an empty line.
        if (buf[i] != 0x46 || i == 0 || !_afterEmpty(buf, i)) continue;
        final found = _separator(buf, i, last);
        if (found == null) break; // the line goes on in the next piece
        if (!found) continue;
        final whole = !tooLarge && i - start <= max;
        yield (
          bytes: whole ? Uint8List.sublistView(buf, start, i) : null,
          end: at - buf.length + i,
        );
        tooLarge = false;
        start = i;
      }
      from = i;
    } else {
      from = buf.length;
    }
    if (!last && buf.length - start > max) {
      // Only what tells whether a new message begins is kept.
      tooLarge = true;
      start = from - 4;
    }
    buf = Uint8List.fromList(Uint8List.sublistView(buf, start));
    from -= start;
  }
  if (buf.isEmpty) return;
  yield (bytes: tooLarge || buf.length > max ? null : buf, end: at);
}

bool _afterEmpty(Uint8List b, int i) {
  if (b[i - 1] != _lf) return false;
  var j = i - 2;
  if (j >= 0 && b[j] == _cr) j--;
  return j >= 0 && b[j] == _lf;
}

final _time = RegExp(r'\d:\d\d\b.*\b(19|20)\d\d\b');

/// Whether the line at [i] begins a message; null when it is cut off. Some
/// programs do not mark a line of the text that begins with "From ", so the
/// line needs a time and a year, or nothing at all after the word.
bool? _separator(Uint8List b, int i, bool last) {
  const word = [0x46, 0x72, 0x6f, 0x6d, 0x20];
  for (var k = 0; k < word.length; k++) {
    if (i + k >= b.length) return last ? false : null;
    if (b[i + k] != word[k]) return false;
  }
  final to = i + 500 < b.length ? i + 500 : b.length;
  var end = i;
  while (end < to && b[end] != _lf) {
    end++;
  }
  if (end == b.length && !last) return null;
  final line = String.fromCharCodes(b, i + word.length, end).trim();
  return line.isEmpty || _time.hasMatch(line);
}
