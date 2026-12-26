/// Whether version [a] is newer than [b], by the rules of semver.org as far
/// as Mailmux uses them: `0.1.0-beta.3`, `0.1.0`. False for what is no
/// version, such as that of a build of one's own.
bool isNewerVersion(String a, String b) {
  final x = _parse(a), y = _parse(b);
  if (x == null || y == null) return false;
  for (var i = 0; i < 3; i++) {
    if (x.$1[i] != y.$1[i]) return x.$1[i] > y.$1[i];
  }
  final p = x.$2, q = y.$2;
  // The finished version comes after its betas.
  if (p.isEmpty || q.isEmpty) return p.isEmpty && q.isNotEmpty;
  for (var i = 0; i < p.length && i < q.length; i++) {
    if (p[i] == q[i]) continue;
    final n = int.tryParse(p[i]), m = int.tryParse(q[i]);
    if (n != null && m != null) return n > m;
    if (n != null || m != null) return m != null;
    return p[i].compareTo(q[i]) > 0;
  }
  return p.length > q.length;
}

(List<int>, List<String>)? _parse(String v) {
  final m = RegExp(
    r'^(\d{1,9})\.(\d{1,9})\.(\d{1,9})(?:-([0-9A-Za-z.-]+))?(?:\+.*)?$',
  ).firstMatch(v);
  if (m == null) return null;
  return (
    [for (var i = 1; i < 4; i++) int.parse(m[i]!)],
    m[4]?.split('.') ?? const [],
  );
}
