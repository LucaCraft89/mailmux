/// Finds words in a text or in the HTML of a mail, as a reader sees them:
/// upper and lower case and accents make no difference, tags within a line
/// are passed over, and spaces count as one.
library;

/// Enough to step through; more would only make the page slow.
const maxFound = 1000;

/// A part of the source from [start] to [end] that belongs to match [n].
typedef Found = ({int n, int start, int end});

/// Where [needles] are in the plain [text].
List<Found> findInText(String text, List<String> needles) {
  final wanted = _wanted(needles);
  if (wanted.isEmpty) return const [];
  final s = _Seen();
  for (var i = 0; i < text.length; i++) {
    final c = text.codeUnitAt(i);
    // A single new line may only be where the sender's program wrapped it.
    if (c == 10 && i + 1 < text.length && text.codeUnitAt(i + 1) == 10) {
      s.wall();
    } else {
      s.add(c, i, i + 1, 0);
    }
  }
  return s.find(wanted);
}

/// Where [needles] are in [html], which the server cleaned: tags are closed.
/// A match that runs over a tag is in more than one part.
List<Found> findInHtml(String html, List<String> needles) {
  final wanted = _wanted(needles);
  if (wanted.isEmpty) return const [];
  final s = _Seen();
  var at = 0;
  var piece = 0;
  // Inside of what does not show: its name, and how deep.
  String? hidden;
  var depth = 0;

  void words(int from, int to) {
    for (var i = from; i < to; i++) {
      var c = html.codeUnitAt(i);
      if (c == 0x26) {
        final e = _entity.matchAsPrefix(html, i);
        if (e != null && e.end <= to) {
          for (final c in _character(e[1]!)) {
            s.add(c, i, e.end, piece);
          }
          i = e.end - 1;
          continue;
        }
      }
      if (c == 10 || c == 13) c = 32;
      s.add(c, i, i + 1, piece);
    }
  }

  for (final m in _tag.allMatches(html)) {
    if (hidden == null) words(at, m.start);
    at = m.end;
    piece++;
    final name = m[2]?.toLowerCase();
    if (name == null) continue; // a comment
    final closes = m[1] == '/';
    if (hidden != null) {
      if (name == hidden && (depth += closes ? -1 : 1) == 0) hidden = null;
    } else if (!closes &&
        !_empty.contains(name) &&
        (_unseen.contains(name) || _hides.hasMatch(m[3]!))) {
      hidden = name;
      depth = 1;
    } else if (name == 'br') {
      s.add(32, m.start, m.end, piece++);
    } else if (_blocks.contains(name)) {
      s.wall();
    }
  }
  if (hidden == null) words(at, html.length);
  return s.find(wanted);
}

/// [html] with every match in a `<mark data-f="number">`.
String markInHtml(String html, List<Found> found) {
  if (found.isEmpty) return html;
  final out = StringBuffer();
  var at = 0;
  for (final f in found) {
    out
      ..write(html.substring(at, f.start))
      ..write('<mark data-f="${f.n}">')
      ..write(html.substring(f.start, f.end))
      ..write('</mark>');
    at = f.end;
  }
  out.write(html.substring(at));
  return out.toString();
}

/// How many matches [found] is the parts of.
int countOf(List<Found> found) => found.isEmpty ? 0 : found.last.n + 1;

final _tag = RegExp(
  '<!--.*?-->|<(/?)([a-zA-Z][a-zA-Z0-9]*)'
  '((?:"[^"]*"|\'[^\']*\'|[^\'">])*)>',
  dotAll: true,
);
final _entity = RegExp('&(#[0-9]+|#[xX][0-9a-fA-F]+|[a-z]+);');
final _hides = RegExp(
  r'(display\s*:\s*none|visibility\s*:\s*hidden|max-height\s*:\s*0(?![.\d])'
  r'|font-size\s*:\s*0(?![.\d]))',
  caseSensitive: false,
);
const _empty = {'br', 'img', 'hr', 'col', 'wbr', 'input', 'meta', 'link'};
const _unseen = {'style', 'script', 'title', 'head', 'template', 'textarea'};
const _blocks = {
  'p', 'div', 'li', 'ul', 'ol', 'dl', 'dt', 'dd', 'h1', 'h2', 'h3', 'h4', //
  'h5', 'h6', 'blockquote', 'pre', 'table', 'tr', 'td', 'th', 'hr', 'center',
  'section', 'article', 'header', 'footer', 'figure', 'caption', 'body',
};

List<int> _character(String entity) {
  if (entity.startsWith('#')) {
    final hex = entity[1] == 'x' || entity[1] == 'X';
    final n = int.tryParse(entity.substring(hex ? 2 : 1), radix: hex ? 16 : 10);
    return n == null || n > 0x10FFFF || n >= 0xD800 && n < 0xE000
        ? const [0xFFFD]
        : String.fromCharCode(n).codeUnits;
  }
  return switch (entity) {
    'nbsp' => const [32],
    'amp' => const [0x26],
    'lt' => const [0x3C],
    'gt' => const [0x3E],
    'quot' => const [0x22],
    'apos' => const [0x27],
    _ => const [0xFFFD],
  };
}

List<String> _wanted(List<String> needles) => [
  for (final n in needles)
    if (_plain(n) case final w when w.isNotEmpty) w,
]..sort((a, b) => b.length.compareTo(a.length));

String _plain(String s) {
  final seen = _Seen();
  for (final c in s.codeUnits) {
    seen.add(c == 10 ? 32 : c, 0, 0, 0);
  }
  return String.fromCharCodes(seen.chars).trim();
}

/// What a reader sees, and where each character of it came from.
class _Seen {
  final chars = <int>[];
  final _from = <int>[];
  final _to = <int>[];
  final _piece = <int>[];

  void add(int c, int from, int to, int piece) {
    // Accents of their own, and what takes no room.
    if (c >= 0x300 && c < 0x370 ||
        c == 0xAD ||
        c >= 0x200B && c <= 0x200F ||
        c == 0xFEFF) {
      if (_piece.isNotEmpty && _piece.last == piece) _to.last = to;
      return;
    }
    final space = c == 32 || c == 10 || c == 9 || c == 13 || c == 0xA0;
    if (space && (chars.isEmpty || chars.last == 32 || chars.last == 10)) {
      return;
    }
    chars.add(space ? 32 : _base(c));
    _from.add(from);
    _to.add(to);
    _piece.add(piece);
  }

  /// Nothing matches over this.
  void wall() {
    if (chars.isEmpty || chars.last == 10) return;
    chars.add(10);
    _from.add(0);
    _to.add(0);
    _piece.add(-1);
  }

  List<Found> find(List<String> wanted) {
    final text = String.fromCharCodes(chars);
    final pattern = RegExp(wanted.map(RegExp.escape).join('|'));
    final out = <Found>[];
    var n = 0;
    for (final m in pattern.allMatches(text)) {
      if (n == maxFound) break;
      var i = m.start;
      while (i < m.end) {
        final first = i;
        while (i < m.end && _piece[i] == _piece[first]) {
          i++;
        }
        out.add((n: n, start: _from[first], end: _to[i - 1]));
      }
      n++;
    }
    return out;
  }
}

const _accented =
    'àáâãäåāăąçćĉċčďđèéêëēĕėęěĝğġģĥħìíîïĩīĭįıĵķĺļľŀłñńņňòóôõöøōŏőŕŗřśŝşšșţťŧțùúûüũūŭůűųŵýÿŷźżž’‘“”';
const _bare =
    'aaaaaaaaacccccddeeeeeeeeegggghhiiiiiiiiijklllllnnnnooooooooorrrsssssttttuuuuuuuuuuwyyyzzz\'\'""';
final _bases = {
  for (var i = 0; i < _accented.length; i++)
    _accented.codeUnitAt(i): _bare.codeUnitAt(i),
};

/// Lower case, without an accent.
int _base(int c) {
  if (c < 0x80) return c >= 0x41 && c <= 0x5A ? c + 32 : c;
  if (c >= 0xD800 && c < 0xE000) return c;
  final lower = String.fromCharCode(c).toLowerCase();
  final l = lower.length == 1 ? lower.codeUnitAt(0) : c;
  return _bases[l] ?? l;
}
