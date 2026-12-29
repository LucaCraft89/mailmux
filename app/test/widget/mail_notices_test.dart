import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/api/api_client.dart';
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/core/push/device_push.dart';
import 'package:mailmux/core/push/mail_notices.dart';
import 'package:mailmux/features/accounts/account_scope.dart';
import 'package:mailmux/features/compose/compose_screen.dart';
import 'package:mailmux/features/mail/mail_controllers.dart';
import 'package:mailmux/features/mail/mail_view.dart';
import 'package:mailmux/features/mail/notice_opener.dart';
import 'package:mailmux/features/mail/thread_view.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../helpers/fakes.dart';

/// Writes down what the phone would show.
class _Tray implements NoticeTray {
  final log = <String>[];
  final there = <String>{};

  @override
  Future<void> show(
    MailNotice n, {
    required bool alert,
    Uint8List? avatar,
    Uint8List? picture,
  }) async {
    there.add(n.threadId);
    log.add(
      '${n.sender}: ${n.subject}${alert ? ' !' : ''}'
      '${avatar == null ? '' : ' +face'}${picture == null ? '' : ' +picture'}',
    );
  }

  @override
  Future<bool> has(String threadId) async => there.contains(threadId);

  @override
  Future<void> cancel(String threadId) async {
    there.remove(threadId);
    log.add('gone $threadId');
  }

  @override
  Future<void> group(
    List<MailNotice> all, {
    List<MailNotice> fresh = const [],
  }) async {}
}

void main() {
  Map<String, dynamic> notice(String thread, String message, {int? picture}) =>
      {
        'message_id': message,
        'thread_id': thread,
        'account_id': accountId,
        'account': 'Work',
        'from_addr': '$thread@x.example',
        'from_name': 'From $thread',
        'subject': 'About $message',
        'snippet': 'Hello',
        'picture': picture,
      };

  test('every conversation has its own number', () {
    const a = '01a2be21-7ccd-76d0-b23a-9cdee34208bc';
    const b = '01a2be21-7cf8-7372-aa58-6c0329a233ae';
    expect(noticeId(a), isNot(noticeId(b)));
    // Times 16 in the plugin, and 32 bits.
    expect(noticeId(a), inInclusiveRange(1, 0xfffffff));
  });

  test('new mail is shown once, with its pictures, until it is read', () async {
    SharedPreferences.setMockInitialValues({});
    final prefs = await SharedPreferences.getInstance();
    var list = <Object>[notice('old', 'm0')];
    var down = false;
    var unreachable = 0;
    MailNotices.retry = Duration.zero;
    final tray = _Tray();
    final api = MailmuxApi(
      server: Uri.parse('https://mail.example.com'),
      token: 'tok',
      client: RecordingClient((req) {
        if (unreachable > 0) {
          unreachable--;
          throw http.ClientException('no network');
        }
        if (down) return jsonResponse({'error': 'x'}, 502);
        final p = req.url.path;
        if (p == '/api/v1/push/mail') return jsonResponse(list);
        if (p == '/api/v1/messages/m2/attachments/3/thumbnail') {
          return http.Response.bytes([1], 200);
        }
        return jsonResponse({'error': 'not found'}, 404);
      }, []),
    );
    final notices = MailNotices(api, tray, prefs);

    // Turned on now: what is there gets none.
    await notices.start();
    expect(await notices.onPush(), isTrue);
    expect(tray.log, isEmpty);

    list = [
      notice('b', 'm2', picture: 3),
      notice('a', 'm1'),
      notice('old', 'm0'),
    ];
    expect(await notices.onPush(), isTrue);
    expect(tray.log, [
      'From a: About m1',
      'From b: About m2 !',
      'From b: About m2 +picture',
    ]);
    tray.log.clear();
    expect(await notices.onPush(), isTrue);
    expect(tray.log, isEmpty);

    // A reply replaces the one of its conversation; read mail goes.
    list = [notice('a', 'm3')];
    await notices.onPush();
    expect(tray.log, ['gone b', 'gone old', 'From a: About m3 !']);
    tray.log.clear();
    list = [notice('c', 'm4')];
    await notices.tidy();
    expect(tray.log, ['gone a']);
    // Its push is still to come.
    await notices.onPush();
    expect(tray.log.last, 'From c: About m4 !');

    // Just woken up: gets through at the third try, not later.
    unreachable = 2;
    expect(await notices.onPush(), isTrue);
    unreachable = 3;
    expect(await notices.onPush(), isFalse);

    down = true;
    expect(await notices.onPush(), isFalse);
  });

  testWidgets('a tapped notification opens its conversation', (tester) async {
    openedNotice.value = (account: 'a1', threadId: 't9', subject: 'Lunch');
    await pumpApp(
      tester,
      size: const Size(400, 800),
      stored: {
        'server_url': 'https://mail.example.com',
        'session_token': 'tok',
      },
      handler: (req) => switch (req.url.path) {
        '/api/v1/setup' => jsonResponse({'needs_setup': false}),
        '/api/v1/auth/me' => jsonResponse(meJson()),
        '/api/v1/accounts' => jsonResponse([accountJson()]),
        _ => jsonResponse(<Object>[]),
      },
    );
    await settle(tester);
    expect(
      tester.widget<ThreadScreen>(find.byType(ThreadScreen)).threadId,
      't9',
    );
    expect(openedNotice.value, isNull);

    // The stack of them: the inbox, which has all of them.
    final c = ProviderScope.containerOf(
      tester.element(find.byType(ThreadScreen)),
    );
    c
        .read(accountScopeProvider.notifier)
        .select(const AccountScope.account('other'));
    c.read(selectedViewProvider.notifier).selectFolder(Folder.sent);
    openedNotice.value = (account: 'a1', threadId: null, subject: '');
    await settle(tester);
    expect(find.byType(ThreadScreen), findsNothing);
    expect(c.read(selectedViewProvider).folder, Folder.inbox);
    expect(c.read(accountScopeProvider), const AccountScope.account('a1'));

    // A message being written is not closed.
    unawaited(openComposer(tester.element(find.byType(NoticeOpener))));
    await settle(tester);
    expect(find.byType(ComposeScreen), findsOneWidget);
    openedNotice.value = (account: 'a1', threadId: null, subject: '');
    await settle(tester);
    expect(find.byType(ComposeScreen), findsOneWidget);
  });
}
