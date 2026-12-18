import 'package:intl/intl.dart';

/// Gmail-style compact date: time today, "d MMM" this year, short date older.
String formatRelativeDate(
  DateTime? date, {
  required String locale,
  DateTime? now,
}) {
  if (date == null) return '';
  final local = date.toLocal();
  final n = (now ?? DateTime.now()).toLocal();
  if (local.year == n.year && local.month == n.month && local.day == n.day) {
    return DateFormat.Hm(locale).format(local);
  }
  if (local.year == n.year) return DateFormat.MMMd(locale).format(local);
  return DateFormat.yMd(locale).format(local);
}

/// Full timestamp for message headers.
String formatFullDate(DateTime? date, {required String locale}) {
  if (date == null) return '';
  return DateFormat.yMMMd(locale).add_Hm().format(date.toLocal());
}
