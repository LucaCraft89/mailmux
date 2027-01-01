import 'dart:async';
import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:intl/date_symbol_data_local.dart';
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/features/mail/booking_card.dart';
import 'package:mailmux/features/mail/invite_card.dart';
import 'package:mailmux/l10n/l10n.dart';
import 'package:material_ui/material_ui.dart';

import 'package:mailmux/features/settings/calendar_screen.dart';

import '../helpers/fakes.dart';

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
        ProviderScope(
          overrides: [calendarsProvider.overrideWith((_) async => const [])],
          child: MaterialApp(
            localizationsDelegates: AppLocalizations.localizationsDelegates,
            supportedLocales: AppLocalizations.supportedLocales,
            home: Scaffold(body: InviteCard(invite: Invite.fromJson(j))),
          ),
        ),
      );

  testWidgets('one date of a series, and what a later mail changed', (
    tester,
  ) async {
    final j = {
      'method': 'request',
      'title': 'Budget',
      'join': 'https://meet.google.com/abc',
      'start': DateTime.now().add(const Duration(days: 1)).toIso8601String(),
      'organizer': {'name': 'Anna', 'address': 'anna@x.example'},
      'answer_from': 'me@x.example',
      'occurrence': true,
    };
    Future<void> mail(Map<String, dynamic> j) => tester.pumpWidget(
      ProviderScope(
        overrides: [calendarsProvider.overrideWith((_) async => const [])],
        child: MaterialApp(
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          home: Scaffold(
            body: InviteCard(invite: Invite.fromJson(j), messageId: 'm'),
          ),
        ),
      ),
    );
    const buttons = ['invite.join', 'invite.accepted', 'invite.calendar'];
    await mail(j);
    expect(find.textContaining('Only this date'), findsOneWidget);
    for (final b in buttons) {
      expect(find.byKey(Key(b)), findsOneWidget, reason: b);
    }
    await mail({
      ...j,
      'occurrence': false,
      'replaced': {'date': '2026-12-20T10:00:00', 'cancelled': false},
    });
    expect(find.textContaining('Only this date'), findsNothing);
    expect(
      find.textContaining(RegExp('later message changed this event.*2026')),
      findsOneWidget,
    );
    for (final b in buttons) {
      expect(find.byKey(Key(b)), findsNothing, reason: b);
    }
    await mail({
      ...j,
      'replaced': {'date': null, 'cancelled': true},
    });
    expect(find.text('A later message cancelled this event'), findsOneWidget);
  });

  testWidgets('joins the video call, unless it is long over', (tester) async {
    final now = DateTime.now();
    Map<String, dynamic> at(
      Duration d, [
      Map<String, dynamic> more = const {},
    ]) => {
      'method': 'request',
      'title': 'Budget',
      'join': 'https://meet.google.com/abc',
      'start': now.add(d).toIso8601String(),
      ...more,
    };
    final button = find.byKey(const Key('invite.join'));
    await show(tester, at(const Duration(days: 1)));
    expect(button, findsOneWidget);
    expect(find.text('Join on meet.google.com'), findsOneWidget);
    await show(tester, at(const Duration(hours: -1)));
    expect(button, findsOneWidget);
    await show(tester, at(const Duration(days: -9), {'repeats': 'weekly'}));
    expect(button, findsOneWidget);
    await show(tester, at(const Duration(days: -1)));
    expect(button, findsNothing);
    await show(tester, at(const Duration(days: 1), {'method': 'cancel'}));
    expect(button, findsNothing);
    await show(tester, at(const Duration(days: 1), {'join': 'javascript:x'}));
    expect(button, findsNothing);
  });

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

  testWidgets('shows a booking in the time of its place', (tester) async {
    Future<void> card(Map<String, dynamic> j) => tester.pumpWidget(
      ProviderScope(
        overrides: [calendarsProvider.overrideWith((_) async => const [])],
        child: MaterialApp(
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          home: Scaffold(
            body: BookingCard(
              booking: Booking.fromJson(j),
              index: 0,
              messageId: 'm0',
            ),
          ),
        ),
      ),
    );
    final flight = {
      'kind': 'flight',
      'title': 'UA 110 SFO → JFK',
      'start': '2027-03-04T20:15:00-08:00',
      'end': '2027-03-05T06:30:00-05:00',
      'reference': 'RXJ34P',
    };
    await card(flight);
    for (final t in [
      'Flight',
      'UA 110 SFO → JFK',
      'Thu, Mar 4, 2027, 20:15 – Fri, Mar 5, 2027, 06:30',
      'Booking code: RXJ34P',
      'Add to calendar',
    ]) {
      expect(find.text(t), findsOneWidget);
    }
    await card({...flight, 'cancelled': true});
    expect(find.text('Flight · cancelled'), findsOneWidget);
    expect(find.text('Remove from calendar'), findsOneWidget);
  });

  group('answering', () {
    late List<http.Request> sent;
    late String? answer;
    var level = 'normal';
    Map<String, dynamic>? calendar;
    var googleStarts = 0;
    var outlookStarts = 0;
    String? autoCalendar;
    Object? chosen;
    List<Object>? calendars;
    Map<String, String>? placed;
    var plans = <Object>[];

    Future<void> open(WidgetTester tester) async {
      sent = [];
      answer = null;
      final row = {
        'id': 'm0',
        'account_id': accountId,
        'thread_id': 't0',
        'subject': 'Budget',
        'from_addr': 'anna@x.example',
        'from_name': 'Anna',
        'to_addrs': ['me@example.com'],
        'is_seen': true,
        'mailboxes': ['inbox:INBOX'],
      };
      await pumpApp(
        tester,
        stored: {
          'server_url': 'https://mail.example.com',
          'session_token': 't',
        },
        size: const Size(1400, 900),
        handler: (req) {
          if (req.url.path.endsWith('/invite/answer')) {
            sent.add(req);
            answer = (jsonDecode(req.body) as Map)['answer'] as String;
            return jsonResponse({'ok': true});
          }
          if (req.url.path.endsWith('/invite/calendar')) {
            placed = req.url.queryParameters;
            return calendar == null && calendars == null
                ? jsonResponse({'error': 'no_calendar'}, 400)
                : jsonResponse({'result': 'added', 'calendar': 'Work'});
          }
          if (const {
            '/api/v1/oauth/google/status',
            '/api/v1/oauth/microsoft/status',
          }.contains(req.url.path)) {
            return jsonResponse({'configured': true});
          }
          if (req.url.path == '/api/v1/calendar/microsoft') {
            outlookStarts++;
            return jsonResponse({'auth_url': 'https://login.example/'});
          }
          if (req.url.path == '/api/v1/calendar/google') {
            googleStarts++;
            return jsonResponse({'auth_url': 'https://google.example/'});
          }
          if (req.url.path.endsWith('/plans/0/calendar')) {
            chosen = jsonDecode(req.body);
            return jsonResponse({'result': 'added', 'calendar': 'Work'});
          }
          if (req.url.path == '/api/v1/calendar/choose') {
            chosen = jsonDecode(req.body);
            return jsonResponse(calendar ?? {});
          }
          if (req.url.path == '/api/v1/calendars') {
            return calendars == null
                ? jsonResponse({'error': 'not found'}, 404)
                : jsonResponse(calendars!);
          }
          if (req.url.path == '/api/v1/calendar') {
            if (req.method == 'PUT') {
              calendar = {
                'url': 'https://cloud.example.com/',
                'username': 'me',
                'calendars': [
                  {'url': 'https://cloud.example.com/w/', 'name': 'Work'},
                ],
                'calendar': 'https://cloud.example.com/w/',
              };
            }
            return http.Response(jsonEncode(calendar), 200);
          }
          return switch (req.url.path) {
            '/api/v1/setup' => jsonResponse({'needs_setup': false}),
            '/api/v1/auth/me' => jsonResponse(meJson()),
            '/api/v1/accounts' => jsonResponse([
              accountJson(),
              {...accountJson(), 'id': 'a2', 'email': 'work@x.example'},
            ]),
            '/api/v1/mailboxes' => jsonResponse([]),
            '/api/v1/threads' => jsonResponse([threadJson('t0', 'Budget')]),
            '/api/v1/threads/t0' => jsonResponse([row]),
            '/api/v1/messages/m0' => jsonResponse({
              ...row,
              'text': 'Join us',
              'attachments': [],
              'trust': {'level': level, 'reasons': <Object>[]},
              'auto_calendar': autoCalendar,
              'plans': plans,
              'invite': {
                'method': 'request',
                'title': 'Budget',
                'start': '2026-12-24T18:00:00',
                'organizer': {'name': 'Anna', 'address': 'anna@x.example'},
                'answer': answer,
                'answer_from': 'me@example.com',
              },
            }),
            _ => jsonResponse({'error': 'not found'}, 404),
          };
        },
      );
      await tester.tap(find.text('Budget').first);
      await settle(tester);
    }

    bool selected(WidgetTester tester, String a) =>
        tester.widget<ChoiceChip>(find.byKey(Key('invite.$a'))).selected;

    testWidgets('asks first, then mails the organizer', (tester) async {
      level = 'normal';
      await open(tester);
      await tester.tap(find.byKey(const Key('invite.declined')));
      await settle(tester);
      expect(textContaining('anna@x.example gets an email'), findsWidgets);
      await tester.tap(find.text('Cancel'));
      await settle(tester);
      expect(sent, isEmpty);

      await tester.tap(find.byKey(const Key('invite.accepted')));
      await settle(tester);
      await tester.tap(find.byKey(const Key('invite.confirm')));
      await settle(tester);
      expect(jsonDecode(sent.single.body), {
        'answer': 'accepted',
        'subject': 'Accepted: Budget',
      });
      expect(selected(tester, 'accepted'), isTrue);
      expect(selected(tester, 'declined'), isFalse);
    });

    testWidgets('goes to a calendar once one is connected', (tester) async {
      level = 'normal';
      calendar = null;
      await open(tester);
      await tester.tap(find.byKey(const Key('invite.calendar')));
      await settle(tester);
      await tester.tap(find.byKey(const Key('calendar.connect')));
      await settle(tester);
      for (final f in ['url', 'username', 'password']) {
        await tester.enterText(find.byKey(Key('dav.$f')), 'x');
      }
      await tester.tap(find.byKey(const Key('dav.save')));
      await settle(tester);
      expect(find.byKey(const Key('calendar.Work')), findsOneWidget);
      await tester.pageBack();
      await settle(tester);
      await tester.tap(find.byKey(const Key('invite.calendar')));
      await settle(tester);
      expect(textContaining('Added to Work'), findsWidgets);
    });

    testWidgets('says what was added on its own', (tester) async {
      level = 'trusted';
      autoCalendar = 'Work';
      addTearDown(() => autoCalendar = null);
      await open(tester);
      expect(textContaining('Added to Work automatically'), findsWidgets);
      await tester.tap(find.byKey(const Key('invite.declined')));
      await settle(tester);
      await tester.tap(find.byKey(const Key('invite.confirm')));
      await settle(tester);
      expect(textContaining('Removed from Work automatically'), findsWidgets);
      expect(find.byKey(const Key('invite.calendar')), findsNothing);
    });

    testWidgets('sends to Google for its calendar', (tester) async {
      calendar = null;
      await open(tester);
      await tester.tap(find.byKey(const Key('invite.calendar')));
      await settle(tester);
      await tester.tap(find.byKey(const Key('calendar.google')));
      await settle(tester);
      expect(googleStarts, 1);
      // Coming back shows what was connected there.
      calendar = {
        'kind': 'google',
        'url': 'https://apidata.googleusercontent.com/',
        'username': 'me@gmail.example',
        'calendars': [
          {'url': 'https://a/', 'name': 'Me'},
        ],
        'calendar': 'https://a/',
        'auto': true,
        'error': 'google_calendar_auth',
      };
      for (final s in [
        AppLifecycleState.inactive,
        AppLifecycleState.hidden,
        AppLifecycleState.inactive,
        AppLifecycleState.resumed,
      ]) {
        tester.binding.handleAppLifecycleStateChanged(s);
      }
      await settle(tester);
      expect(find.text('Google Calendar'), findsNWidgets(2));
      expect(find.text('me@gmail.example'), findsOneWidget);
      expect(find.byKey(const Key('calendar.error')), findsOneWidget);
      await tester.tap(find.byKey(const Key('calendar.auto')));
      await settle(tester);
      expect(chosen, {'auto': false});
    });

    testWidgets('several calendars', (tester) async {
      level = 'normal';
      Map<String, Object?> at(String id, List<String> names) => {
        'id': id,
        'url': 'https://$id.example/',
        'username': '$id-user',
        'calendars': [
          for (final n in names) {'url': 'https://$id.example/$n/', 'name': n},
        ],
        'calendar': 'https://$id.example/${names.first}/',
        'accounts': <Object>[],
      };
      calendars = [
        at('home', ['Family', 'Sport']),
        at('office', ['Meetings']),
      ];
      addTearDown(() => calendars = null);
      await open(tester);
      // The usual one, or one the user picks.
      await tester.tap(find.byKey(const Key('invite.calendar')));
      await settle(tester);
      expect(placed, isEmpty);
      await tester.tap(find.byKey(const Key('invite.calendars')));
      await settle(tester);
      expect(textContaining('office.example · office-user'), findsWidgets);
      await tester.tap(find.text('Meetings').last);
      await settle(tester);
      expect(placed, {
        'target': 'office',
        'calendar': 'https://office.example/Meetings/',
      });

      unawaited(
        tester
            .state<NavigatorState>(find.byType(Navigator).first)
            .push(
              MaterialPageRoute<void>(builder: (_) => const CalendarScreen()),
            ),
      );
      await settle(tester);
      expect(textContaining('Main · home-user'), findsWidgets);
      await tester.tap(find.text('office.example'));
      await settle(tester);
      await tester.tap(find.byKey(const Key('calendar.for.account.a2')));
      await settle(tester);
      expect(chosen, {
        'id': 'office',
        'accounts': ['a2'],
      });
      await tester.ensureVisible(find.byKey(const Key('calendar.main')));
      await settle(tester);
      await tester.tap(find.byKey(const Key('calendar.main')));
      await settle(tester);
      expect(chosen, {'id': 'office', 'main': true});
    });

    testWidgets('sends to Microsoft for an Outlook calendar', (tester) async {
      calendar = null;
      await open(tester);
      await tester.tap(find.byKey(const Key('invite.calendar')));
      await settle(tester);
      await tester.tap(find.byKey(const Key('calendar.microsoft')));
      await settle(tester);
      expect(outlookStarts, 1);
      calendar = {
        'kind': 'microsoft',
        'url': 'https://outlook.live.com/calendar/',
        'username': 'me@outlook.example',
        'calendars': [
          {'url': 'AQ=', 'name': 'Me'},
        ],
        'calendar': 'AQ=',
        'auto': true,
        'error': 'outlook_calendar_auth',
      };
      for (final s in [
        AppLifecycleState.inactive,
        AppLifecycleState.hidden,
        AppLifecycleState.inactive,
        AppLifecycleState.resumed,
      ]) {
        tester.binding.handleAppLifecycleStateChanged(s);
      }
      await settle(tester);
      expect(find.text('Outlook'), findsNWidgets(2));
      expect(textContaining('Outlook no longer lets'), findsWidgets);
      await tester.tap(find.byKey(const Key('calendar.signin')));
      await settle(tester);
      expect(outlookStarts, 2);
    });

    testWidgets('completes a plan from the text', (tester) async {
      level = 'normal';
      calendar = {'calendar': 'x'};
      plans = [
        {
          'text': 'Dinner at Marco’s at 8?',
          'title': 'Dinner',
          'time': '20:00:00',
          'place': 'Marco’s',
        },
        {'text': 'Lunch on 1 May 2020', 'date': '2020-05-01'},
      ];
      addTearDown(() => plans = []);
      await open(tester);
      expect(find.byKey(const Key('plan.1')), findsNothing, reason: 'over');
      await tester.tap(find.byKey(const Key('plan.0.add')));
      await settle(tester);
      // The text names no day.
      FilledButton save() => tester.widget(find.byKey(const Key('plan.save')));
      expect(save().onPressed, isNull);
      await tester.tap(find.byKey(const Key('plan.date')));
      await settle(tester);
      await tester.tap(find.text('OK'));
      await settle(tester);
      expect(find.text('21:00'), findsOneWidget);
      await tester.tap(find.byKey(const Key('plan.save')));
      await settle(tester);
      final now = DateTime.now();
      expect(chosen, {
        'title': 'Dinner',
        'start': DateTime(
          now.year,
          now.month,
          now.day,
          20,
        ).toUtc().toIso8601String(),
        'end': DateTime(
          now.year,
          now.month,
          now.day,
          21,
        ).toUtc().toIso8601String(),
        'location': 'Marco’s',
      });
      expect(textContaining('Added to Work'), findsWidgets);
    });

    testWidgets('is not offered on suspicious mail', (tester) async {
      level = 'suspicious';
      await open(tester);
      expect(find.byKey(const Key('invite')), findsOneWidget);
      expect(find.byKey(const Key('invite.accepted')), findsNothing);
      expect(find.byKey(const Key('invite.calendar')), findsNothing);
    });
  });
}
