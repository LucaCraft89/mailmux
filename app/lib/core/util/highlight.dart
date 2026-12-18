import 'package:flutter/painting.dart';

/// Splits [text] into spans, giving every case-insensitive occurrence of any
/// of [terms] the [highlight] style.
List<TextSpan> highlightSpans(
  String text,
  List<String> terms,
  TextStyle highlight,
) {
  final cleaned = terms.map((t) => t.trim()).where((t) => t.isNotEmpty).toList()
    ..sort((a, b) => b.length.compareTo(a.length));
  if (cleaned.isEmpty || text.isEmpty) return [TextSpan(text: text)];
  final pattern = RegExp(
    cleaned.map(RegExp.escape).join('|'),
    caseSensitive: false,
  );
  final spans = <TextSpan>[];
  var last = 0;
  for (final m in pattern.allMatches(text)) {
    if (m.start == m.end) continue;
    if (m.start > last) {
      spans.add(TextSpan(text: text.substring(last, m.start)));
    }
    spans.add(TextSpan(text: text.substring(m.start, m.end), style: highlight));
    last = m.end;
  }
  if (last < text.length) spans.add(TextSpan(text: text.substring(last)));
  return spans;
}
