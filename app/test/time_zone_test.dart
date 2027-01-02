import 'package:flutter_test/flutter_test.dart';
import 'package:intl/date_symbol_data_local.dart';
import 'package:mailmux/core/time_zone/time_zone.dart';
import 'package:mailmux/core/time_zone/time_zone_io.dart';
import 'package:mailmux/features/mail/snooze.dart';

void main() {
  test('only a search for days needs the time zone', () async {
    expect(await timeZoneFor('from:bea report'), isNull);
    expect(await timeZoneFor('the day after'), isNull);
    expect(await timeZoneFor('report after:2027/01/02'), isNotEmpty);
    expect(await timeZoneFor('-Before:2027/01/02'), isNotEmpty);
  });

  test('the time zone by name or offset', () {
    expect(linuxTimeZone(tz: ':Europe/Rome'), 'Europe/Rome');
    expect(linuxTimeZone(tz: '', file: '/nowhere'), isNull);
    expect(offset(const Duration(hours: 5, minutes: 30)), '+05:30');
    expect(offset(const Duration(hours: -3, minutes: -30)), '-03:30');
    expect(offset(Duration.zero), '+00:00');
  });

  // Goes wrong only where the clocks change between the two days (run with
  // TZ=Europe/Rome).
  test('a week from now is not today', () async {
    await initializeDateFormatting('en');
    final now = DateTime(2027, 3, 22, 9);
    String at(int day) =>
        formatSnooze(DateTime(2027, 3, day, 8), locale: 'en', now: now);
    expect(at(28), 'Sun 08:00');
    expect(at(29), 'Mar 29 08:00');
  });
}
