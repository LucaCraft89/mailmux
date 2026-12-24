import 'package:intl/intl.dart';

/// The time in an HTTP `Date` header, or null.
DateTime? parseHttpDate(String? s) {
  if (s == null) return null;
  try {
    return DateFormat('EEE, dd MMM yyyy HH:mm:ss', 'en_US').parseUtc(s);
  } on FormatException {
    return null;
  }
}
