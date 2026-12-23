import 'package:flutter_test/flutter_test.dart';
import 'package:intl/date_symbol_data_local.dart';
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/features/mail/invite_card.dart';
import 'package:mailmux/l10n/l10n.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  setUpAll(initializeDateFormatting);

  String time(Map<String, dynamic> j) =>
      inviteTime(Invite.fromJson(j), locale: 'en', allDay: 'all day');

  test('times', () {
    // Without an offset: exactly as written.
    expect(
      time({'start': '2026-12-24T18:00:00', 'end': '2026-12-24T19:30:00'}),
      'Thu, Dec 24, 2026, 18:00 – 19:30',
    );
    expect(
      Invite.fromJson({'start': '2026-12-24T18:00:00+01:00'}).start,
      DateTime.utc(2026, 12, 24, 17).toLocal(),
    );
    expect(
      time({'start': '2026-12-24', 'all_day': true}),
      'Thu, Dec 24, 2026, all day',
    );
    expect(
      time({'start': '2026-12-24', 'end': '2026-12-26', 'all_day': true}),
      'Thu, Dec 24, 2026 – Sat, Dec 26, 2026',
    );
    expect(time({}), '');
  });

  Future<void> show(WidgetTester tester, Map<String, dynamic> j) =>
      tester.pumpWidget(
        MaterialApp(
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          home: Scaffold(body: InviteCard(invite: Invite.fromJson(j))),
        ),
      );

  testWidgets('shows an invitation, an answer and a cancellation', (
    tester,
  ) async {
    await show(tester, {
      'method': 'request',
      'title': 'Budget',
      'location': 'Room 2',
      'start': '2026-12-24T18:00:00',
      'time_zone': 'Customized Zone',
      'repeats': 'weekly',
      'organizer': {'name': 'Anna', 'address': 'anna@x.example'},
      'attendees': [
        for (var n = 0; n < 7; n++) {'address': 'g$n@x.example'},
      ],
    });
    for (final t in [
      'Invitation',
      'Budget',
      'Room 2',
      'Repeats every week',
      'Organised by Anna',
    ]) {
      expect(find.text(t), findsOneWidget);
    }
    expect(find.textContaining('Customized Zone'), findsOneWidget);
    expect(find.textContaining('7 guests: g0@x.example'), findsOneWidget);

    await show(tester, {
      'method': 'reply',
      'attendees': [
        {'name': 'Bo', 'address': 'bo@x.example', 'status': 'declined'},
      ],
    });
    expect(find.text('Bo declined'), findsOneWidget);
    expect(find.textContaining('guest'), findsNothing);

    await show(tester, {'method': 'cancel', 'title': 'Budget'});
    expect(find.text('Cancelled event'), findsOneWidget);
  });
}
