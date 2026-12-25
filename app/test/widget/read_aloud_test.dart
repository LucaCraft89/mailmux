import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/speech/speaker.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

class _FakeSpeaker implements Speaker {
  final said = <(String, String)>[];
  bool voice = true;
  Completer<void>? _now;

  void finish() => _now!.complete();
  bool get speaking => _now != null && !_now!.isCompleted;

  @override
  Future<void> speak(String text, String language) {
    if (!voice) throw const NoVoice();
    said.add((text, language));
    return (_now = Completer()).future;
  }

  @override
  Future<void> stop() async {
    if (speaking) _now!.complete();
  }
}

void main() {
  late _FakeSpeaker speaker;

  Future<void> open(WidgetTester tester, {bool canSpeak = true}) async {
    speaker = _FakeSpeaker();
    final row = {
      'id': 'm0',
      'account_id': accountId,
      'thread_id': 't0',
      'subject': 'Re: Dinner',
      'from_addr': 'ann@example.org',
      'from_name': 'Ann',
      'to_addrs': ['me@example.com'],
      'is_seen': true,
      'mailboxes': ['inbox:INBOX'],
    };
    http.Response route(http.Request req) => switch (req.url.path) {
      '/api/v1/setup' => jsonResponse({'needs_setup': false}),
      '/api/v1/auth/me' => jsonResponse(meJson()),
      '/api/v1/accounts' => jsonResponse([accountJson()]),
      '/api/v1/mailboxes' => jsonResponse([]),
      '/api/v1/threads' => jsonResponse([threadJson('t0', 'Re: Dinner')]),
      '/api/v1/threads/t0' => jsonResponse([row]),
      '/api/v1/messages/m0' => jsonResponse({
        ...row,
        'text': '',
        'html':
            '<div style="display:none">Preview line</div>'
            '<p>Shall we meet at the station?</p><p>Bring the book.</p>'
            '<p>See you.</p>'
            '<div class="gmail_quote">On Friday, Bob wrote:'
            '<blockquote>Older mail</blockquote></div>',
        'attachments': [],
      }),
      _ => jsonResponse({'error': 'not found'}, 404),
    };
    await pumpApp(
      tester,
      size: const Size(1400, 1400),
      handler: route,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      overrides: [speakerProvider.overrideWithValue(canSpeak ? speaker : null)],
    );
    await tester.tap(find.text('Re: Dinner').first);
    await settle(tester);
    await tester.tap(find.byKey(const Key('messageMore.m0')));
    await settle(tester);
  }

  Future<void> tap(WidgetTester tester, String key) async {
    await tester.tap(find.byKey(Key(key)));
    await settle(tester);
  }

  testWidgets('reads what the sender wrote, with pause and skip', (
    tester,
  ) async {
    await open(tester);
    await tap(tester, 'readAloud.m0');
    expect(speaker.said, [('Shall we meet at the station?', 'en')]);
    expect(find.byKey(const Key('reading.m0')), findsOneWidget);

    speaker.finish();
    await settle(tester);
    expect(speaker.said.last.$1, 'Bring the book.');

    await tap(tester, 'reading.pause');
    expect(speaker.speaking, isFalse);
    expect(speaker.said, hasLength(2));
    await tap(tester, 'reading.pause');
    expect(speaker.said.last.$1, 'Bring the book.', reason: 'from its start');

    await tap(tester, 'reading.back');
    expect(speaker.said.last.$1, 'Shall we meet at the station?');
    await tap(tester, 'reading.next');
    await tap(tester, 'reading.next');
    expect(speaker.said.last.$1, 'See you.', reason: 'no older mail after it');
    speaker.finish();
    await settle(tester);
    expect(find.byKey(const Key('reading.m0')), findsNothing);
    expect(speaker.said, hasLength(6));
  });

  testWidgets('falls silent when the message is folded', (tester) async {
    await open(tester);
    await tap(tester, 'readAloud.m0');
    expect(speaker.speaking, isTrue);
    await tester.tap(find.text('Ann').last);
    await settle(tester);
    expect(speaker.speaking, isFalse);
  });

  testWidgets('says so when there is no voice', (tester) async {
    await open(tester);
    speaker.voice = false;
    await tap(tester, 'readAloud.m0');
    expect(textContaining('No voice on this device'), findsWidgets);
    expect(find.byKey(const Key('reading.m0')), findsNothing);
    await tester.pump(const Duration(seconds: 10));
  });

  testWidgets('not offered where the app cannot speak', (tester) async {
    await open(tester, canSpeak: false);
    expect(find.byKey(const Key('messageMore.m0')), findsOneWidget);
    expect(find.byKey(const Key('readAloud.m0')), findsNothing);
  });
}
