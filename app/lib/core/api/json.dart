/// Small, null-tolerant readers for JSON maps decoded from the server.
///
/// The server contract (docs/dev/api.md) is strict, but a client must not crash
/// when an optional field is null or a newer server adds/removes something.
typedef Json = Map<String, dynamic>;

String jString(Json j, String key, [String fallback = '']) {
  final v = j[key];
  if (v is String) return v;
  if (v == null) return fallback;
  return v.toString();
}

String? jStringOrNull(Json j, String key) {
  final v = j[key];
  if (v == null) return null;
  return v is String ? v : v.toString();
}

bool jBool(Json j, String key, [bool fallback = false]) {
  final v = j[key];
  return v is bool ? v : fallback;
}

int jInt(Json j, String key, [int fallback = 0]) {
  final v = j[key];
  if (v is int) return v;
  if (v is num) return v.toInt();
  if (v is String) return int.tryParse(v) ?? fallback;
  return fallback;
}

int? jIntOrNull(Json j, String key) {
  final v = j[key];
  if (v is int) return v;
  if (v is num) return v.toInt();
  return null;
}

DateTime? jDate(Json j, String key) {
  final v = j[key];
  if (v is! String || v.isEmpty) return null;
  return DateTime.tryParse(v)?.toUtc();
}

List<String> jStringList(Json j, String key) {
  final v = j[key];
  if (v is! List) return const [];
  return [
    for (final e in v)
      if (e != null) e.toString(),
  ];
}

Json jMap(Json j, String key) {
  final v = j[key];
  return v is Map<String, dynamic> ? v : const {};
}

List<Json> asJsonList(Object? v) {
  if (v is! List) return const [];
  return [
    for (final e in v)
      if (e is Map<String, dynamic>) e,
  ];
}

Json asJson(Object? v) => v is Map<String, dynamic> ? v : <String, dynamic>{};
