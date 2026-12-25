import '../compose/outgoing.dart';

/// Where the older mail that [html] quotes at its end begins, or null when it
/// quotes none, is a forward, or has something written below the quote. The
/// part before is what the sender wrote; a browser closes the tags left open.
///
/// [html] is what the server cleaned, so its tags are lower case, closed and
/// without `<` in attributes.
int? quoteStartHtml(String html) {
  final q = quoteInHtml(html);
  return q == null || q.end < html.length ? null : q.start;
}

/// The older mail that [html] quotes. It ends before the end of [html] where
/// more follows: a disclaimer, a picture, or words of the sender.
({int start, int end})? quoteInHtml(String html) {
  var tried = 0;
  for (final m in _candidate.allMatches(html)) {
    if (++tried > 40) return null;
    final tag = m[0]!;
    final name = tag.startsWith('<div')
        ? 'div'
        : tag.startsWith('<hr')
        ? 'hr'
        : 'blockquote';
    var start = m.start;
    final int end;
    if (name == 'hr' || tag.contains('border-top')) {
      // Outlook: a line, then "From: … Sent: …", then the older mail.
      final after = _text(html, m.end, m.end + 3000);
      if (!_header.hasMatch(after)) continue;
      end = html.length;
    } else {
      end = _closing(html, m.start, name);
      final inside = _text(html, m.end, m.end + 3000);
      if (_forwarded.hasMatch(inside)) continue;
      final line = _lineBefore(html, m.start);
      if (line != null) {
        start = line;
      } else if (!tag.contains('_quote') && !_wrote.hasMatch(inside)) {
        continue; // An indented paragraph, or a passage from elsewhere.
      }
    }
    final below = html.substring(end);
    final more =
        !_nothing(_text(below, 0, below.length)) ||
        below.contains('<img') && !below.contains('gmail_signature');
    // Answers between the lines of the quote need the quote.
    if (more && below.contains('<blockquote')) return null;
    if (_text(html, 0, start).isEmpty &&
        !html.substring(0, start).contains('<img')) {
      return null; // Nothing else to show.
    }
    return (start: start, end: more ? end : html.length);
  }
  return null;
}

/// The same for a plain [text].
int? quoteStartText(String text) {
  final lines = text.split('\n');
  var at = 0;
  final starts = [for (final l in lines) (at += l.length + 1) - l.length - 1];
  int? cut;
  for (var i = 0; i < lines.length; i++) {
    if (_original.hasMatch(lines[i])) {
      cut = i;
      break;
    }
  }
  if (cut == null) {
    // The last block of `>` lines, with at most a signature below.
    var i = lines.length - 1;
    final last = lines.lastIndexWhere((l) => l.startsWith('>'));
    if (last < 0 || !_nothing(lines.skip(last + 1).join('\n').trim())) {
      return null;
    }
    i = last;
    while (i >= 0 && (lines[i].startsWith('>') || lines[i].trim().isEmpty)) {
      i--;
    }
    // "On Friday, Anna wrote:", on one line or two.
    if (i >= 0 && lines[i].trimRight().endsWith(':')) {
      if (i > 0 &&
          lines[i - 1].trim().isNotEmpty &&
          !_wrote.hasMatch(lines[i]) &&
          _wrote.hasMatch('${lines[i - 1].trim()} ${lines[i].trim()}')) {
        i--;
      } else if (i > 0 &&
          lines[i].trimLeft().startsWith('<') &&
          lines[i - 1].trim().isNotEmpty) {
        i--;
      }
      cut = i;
    } else {
      cut = i + 1;
    }
  }
  final start = starts[cut];
  return text.substring(0, start).trim().isEmpty ? null : start;
}

/// The text of [html], for a guess at its height.
String textOfHtml(String html) => htmlToText(html);

/// Is [subject] that of a forward? What it carries is then the point.
bool isForwardSubject(String subject) => RegExp(
  r'^\s*(fwd?|i|wg|tr|rv|enc)\s*:',
  caseSensitive: false,
).hasMatch(subject);

final _candidate = RegExp(
  r'<blockquote\b[^>]*>'
  r'|<div\b[^>]*class="[^"]*(?:gmail_quote|yahoo_quoted)[^"]*"[^>]*>'
  r'|<div\b[^>]*style="[^"]*border-top:\s*solid[^"]*"[^>]*>'
  r'|<hr\b[^>]*>',
);

/// "On 3 March, Anna wrote:" at the start.
final _wrote = RegExp(
  r'^.{3,250}?(wrote|ha scritto|scrive|schrieb|a écrit|escribió|escreveu|schreef)\s*:',
  caseSensitive: false,
  dotAll: true,
);

final _forwarded = RegExp(
  r'^\W*(forwarded message|begin forwarded|messaggio inoltrato|inizio messaggio inoltrato)',
  caseSensitive: false,
);

final _original = RegExp(
  r'^\s*-{3,}\s*(original message|messaggio originale)\s*-{3,}',
  caseSensitive: false,
);

/// "From: … Sent: …" of Outlook, in a few languages.
final _header = RegExp(
  r'^(from|da|von|de)\s*:.{3,400}?(sent|date|inviato|data|gesendet|envoyé|enviado)\s*:',
  caseSensitive: false,
  dotAll: true,
);

/// Blank, or only a signature.
bool _nothing(String text) =>
    text.isEmpty || RegExp(r'^-- ?(\n|$)').hasMatch(text);

String _text(String html, int from, int to) {
  if (to > html.length) to = html.length;
  if (from >= to) return '';
  return htmlToText(html.substring(from, to))
      .replaceAll(RegExp(r'<[^>]*$'), '')
      .replaceAll('\u00a0', ' ')
      .trim();
}

/// The end of the element [name] that opens at [from].
int _closing(String html, int from, String name) {
  var depth = 0;
  for (final m in RegExp('<(/?)$name\\b[^>]*>').allMatches(html, from)) {
    depth += m[1]!.isEmpty ? 1 : -1;
    if (depth == 0) return m.end;
  }
  return html.length;
}

/// The start of the line right above [at], if it says who wrote.
int? _lineBefore(String html, int at) {
  final from = at > 1500 ? at - 1500 : 0;
  final tags = RegExp(r'<(p|div|br)\b[^>]*>')
      .allMatches(html.substring(from, at));
  for (final t in tags.toList().reversed) {
    final line = _text(html, from + t.start, at);
    if (line.isEmpty) continue;
    if (line.length > 300) return null;
    if (_wrote.hasMatch(line) && line.endsWith(':')) return from + t.start;
    if (line.endsWith(':') &&
        !line.contains('\n') &&
        line.contains(RegExp(r'\d'))) {
      return from + t.start;
    }
    // Perhaps wrapped over two lines.
    if (!line.endsWith(':')) return null;
  }
  return null;
}
