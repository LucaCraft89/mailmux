/// The word in what the user wrote that speaks of an attached file, or null:
/// to ask before a message without one goes out. [signature] and older mail
/// quoted or forwarded in [text] (plain, Markdown or HTML) do not count.
String? speaksOfAttachment(
  String subject,
  String text, {
  String signature = '',
}) {
  var own = signature.isEmpty ? text : text.replaceFirst(signature, '\n');
  final forwarded = _forwarded.firstMatch(own);
  if (forwarded != null) own = own.substring(0, forwarded.start);
  own = own
      .replaceAll(_blockquote, ' ')
      .replaceAll(_quotedLine, '')
      .replaceAll(_tag, ' ');
  // "Re: Attached plans" is what someone else wrote.
  final said = _answer.hasMatch(subject) ? own : '$subject\n$own';
  return _words.firstMatch(said)?[0];
}

/// In the app's languages and the ones around them.
final _words = RegExp(
  r'(?<!\p{L})(?:'
  r'attach(?:ed|ments?|ing)|enclosed'
  r'|allegat[oaie]|allego|alleghiamo'
  r'|anbei|anhang|angehängt|beigefügt'
  r'|ci-joint(?:e?s?)|pi[eè]ces? jointes?'
  r'|adjunt[oa]s?|adjuntamos'
  r')(?!\p{L})',
  caseSensitive: false,
  unicode: true,
);
final _answer = RegExp(
  r'^\s*(?:re|r|fwd?|i|aw|wg|tr|rv)\s*:',
  caseSensitive: false,
);
final _forwarded = RegExp(r'-{5,} [^\n]{3,60} -{5,}');
final _blockquote = RegExp(r'<blockquote.*</blockquote>', dotAll: true);
final _quotedLine = RegExp(r'^\s*>.*$', multiLine: true);
final _tag = RegExp(r'<[^<>]*>');
