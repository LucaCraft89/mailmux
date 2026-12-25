/// Splits [text] into pieces to read one after the other: whole sentences,
/// without what only makes sense to the eye.
List<String> spokenPieces(String text) {
  final clean = text
      .replaceAll(RegExp('[\u00ad\u034f\u200b-\u200f\u2060-\u2064\ufeff]'), '')
      // The name of the site is enough of a link.
      .replaceAllMapped(
        RegExp(r'<?https?://(?:www\.)?([^\s/<>()?#]+)[^\s<>)]*>?'),
        (m) => m[1]!,
      )
      .replaceAll(RegExp(r'\[(?:image|cid):[^\]]*\]', caseSensitive: false), '')
      .replaceAll(RegExp(r'([-=_*~#+.•·])\1{3,}'), ' ');

  // Mail in plain text breaks its lines within a sentence.
  final blocks = <String>[];
  var open = false;
  for (final raw in clean.split('\n')) {
    final line = raw
        .replaceFirst(RegExp(r'^[\s>•*]+'), '')
        .replaceAll(RegExp(r'\s+'), ' ')
        .trim();
    if (!line.contains(RegExp(r'[\p{L}\p{N}]', unicode: true))) {
      open = false;
      continue;
    }
    if (open) {
      blocks.last = '${blocks.last} $line';
    } else {
      blocks.add(line);
    }
    open = line.length >= 50 && !RegExp(r'[.!?:;]$').hasMatch(line);
  }

  final out = <String>[];
  for (final block in blocks) {
    var piece = '';
    for (final sentence in block.split(RegExp(r'(?<=[.!?…])\s+|(?<=[。！？])'))) {
      if (piece.isNotEmpty && piece.length + sentence.length > 240) {
        out.add(piece);
        piece = '';
      }
      piece = piece.isEmpty ? sentence : '$piece $sentence';
      while (piece.length > 400) {
        final space = piece.lastIndexOf(' ', 400);
        final at = space > 0 ? space : 400;
        out.add(piece.substring(0, at));
        piece = piece.substring(at).trim();
      }
    }
    if (piece.isNotEmpty) out.add(piece);
  }
  return out;
}

/// The language [text] is likely written in, by its small words, or
/// [otherwise] when they don't tell.
String guessLanguage(String text, {required String otherwise}) {
  final sample = text.length > 6000 ? text.substring(0, 6000) : text;
  for (final (script, language) in _scripts) {
    if (script.allMatches(sample).length * 4 > sample.length) return language;
  }
  final count = <String, int>{};
  for (final word in sample.toLowerCase().split(
    RegExp(r'[^\p{L}]+', unicode: true),
  )) {
    for (final e in _small.entries) {
      if (e.value.contains(word)) count[e.key] = (count[e.key] ?? 0) + 1;
    }
  }
  final best = count.entries.toList()
    ..sort((a, b) => b.value.compareTo(a.value));
  if (best.isEmpty || best.first.value < 3) return otherwise;
  if (best.length > 1 && best[1].value == best.first.value) return otherwise;
  return best.first.key;
}

final _scripts = [
  (RegExp('[\u3040-\u30ff]'), 'ja'),
  (RegExp('[\uac00-\ud7af]'), 'ko'),
  (RegExp('[\u4e00-\u9fff]'), 'zh'),
  (RegExp('[\u0400-\u04ff]'), 'ru'),
  (RegExp('[\u0370-\u03ff]'), 'el'),
  (RegExp('[\u0590-\u05ff]'), 'he'),
  (RegExp('[\u0600-\u06ff]'), 'ar'),
];

const _small = {
  'en': {
    'the', 'and', 'of', 'to', 'is', 'you', 'for', 'with', 'this', 'that', //
    'your', 'we', 'are', 'have', 'it', 'be', 'at', 'from', 'will', 'not',
  },
  'it': {
    'il', 'di', 'che', 'è', 'per', 'un', 'una', 'non', 'sono', 'con', //
    'del', 'della', 'le', 'gli', 'si', 'ti', 'ciao', 'anche', 'questo', 'nel',
  },
  'de': {
    'der', 'die', 'und', 'das', 'ist', 'nicht', 'ein', 'eine', 'sie', 'ich', //
    'mit', 'für', 'auf', 'den', 'zu', 'wir', 'von', 'im', 'auch', 'ihre',
  },
  'fr': {
    'le', 'la', 'les', 'et', 'des', 'est', 'vous', 'pour', 'une', 'dans', //
    'que', 'pas', 'nous', 'du', 'sur', 'avec', 'votre', 'je', 'ce', 'au',
  },
  'es': {
    'el', 'los', 'las', 'que', 'y', 'en', 'para', 'por', 'una', 'con', //
    'del', 'su', 'es', 'se', 'no', 'está', 'hola', 'como', 'pero', 'usted',
  },
  'pt': {
    'o', 'os', 'as', 'que', 'e', 'em', 'para', 'uma', 'com', 'do', //
    'da', 'não', 'é', 'você', 'ao', 'seu', 'sua', 'no', 'na', 'olá',
  },
  'nl': {
    'de', 'het', 'een', 'en', 'van', 'is', 'dat', 'niet', 'je', 'op', //
    'met', 'voor', 'zijn', 'ik', 'we', 'ook', 'aan', 'deze', 'wij', 'uw',
  },
};
