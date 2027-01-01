/// Basic address validation for the composer: `local@domain.tld`, optionally
/// wrapped as `Name <local@domain.tld>`. Deliberately simple; the server and
/// SMTP have the final word.
final _addr = RegExp(
  r'^[^\s@<>(),;:"\[\]]+@[^\s@<>(),;:"\[\]]+\.[^\s@<>(),;:"\[\]]{2,}$',
);
final _named = RegExp(r'^\s*"?([^"<]*)"?\s*<([^>]+)>\s*$');

bool isValidEmail(String input) {
  final s = input.trim();
  final m = _named.firstMatch(s);
  return _addr.hasMatch(m != null ? m.group(2)!.trim() : s);
}

/// The bare address of `Name <a@b>` or `a@b`.
String bareAddress(String input) {
  final m = _named.firstMatch(input.trim());
  return (m != null ? m.group(2)! : input).trim().toLowerCase();
}

/// Splits pasted text like "a@b.c, d@e.f; g@h.i" into candidate addresses.
/// The comma of `Rossi, Mario <m@b.c>` belongs to the name.
List<String> splitAddresses(String input) {
  final out = <String>[];
  var name = '';
  for (final m in RegExp(r'(?:"[^"\n]*"|[^,;\n])+').allMatches(input)) {
    final part = m[0]!.trim();
    if (part.isEmpty) continue;
    if (name.isNotEmpty && part.contains('<') && !part.startsWith('<')) {
      out.last = '$name, $part';
      name = '';
      continue;
    }
    out.add(part);
    name = part.contains(RegExp('[@<"]')) ? '' : part;
  }
  return out;
}
