import 'time_zone_io.dart'
    if (dart.library.js_interop) 'time_zone_web.dart'
    as impl;

final _day = RegExp(r'\b(before|after|older|newer):', caseSensitive: false);

/// The time zone the server needs to know when the days in the search [q]
/// begin: its name, or the offset now where the device does not tell. Null
/// for a search without days.
Future<String?> timeZoneFor(String q) async {
  return _day.hasMatch(q) ? timeZoneHere() : null;
}

/// The name of this device's time zone, or else its offset now.
Future<String> timeZoneHere() async {
  final name = await impl.timeZoneName();
  return name != null && _name.hasMatch(name)
      ? name
      : offset(DateTime.now().timeZoneOffset);
}

final _name = RegExp(r'^(UTC|[A-Za-z_]+(/[A-Za-z0-9_+-]+)+)$');

/// "+05:30".
String offset(Duration d) {
  final m = d.inMinutes.abs();
  String two(int n) => '$n'.padLeft(2, '0');
  return '${d.isNegative ? '-' : '+'}${two(m ~/ 60)}:${two(m % 60)}';
}
