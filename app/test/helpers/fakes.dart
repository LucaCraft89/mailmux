import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:mailmux/core/prefs/ui_prefs.dart';
import 'package:mailmux/app.dart';
import 'package:mailmux/core/desktop/desktop_app.dart';
import 'package:mailmux/core/api/api_client.dart';
import 'package:mailmux/core/api/models.dart' show MailNotice;
import 'package:mailmux/core/load_failures.dart';
import 'package:mailmux/core/offline/offline_cache.dart';
import 'package:mailmux/core/offline/offline_store.dart';
import 'package:mailmux/core/providers.dart';
import 'package:mailmux/core/push/device_push.dart';
import 'package:mailmux/core/push/mail_notices.dart';
import 'package:mailmux/core/sse/sse_client.dart';
import 'package:mailmux/core/storage/credential_store.dart';
import 'package:mailmux/features/theme/theme_controller.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

const accountId = '01a28a65-45b3-7668-96f1-1906008fe8c1';

Map<String, dynamic> meJson({bool totp = false, int recoveryCodes = 0}) => {
  'id': 'u1',
  'email': 'me@example.com',
  'display_name': 'Me',
  'role': 'admin',
  'totp_enabled': totp,
  'recovery_codes_left': recoveryCodes,
};

Map<String, dynamic> accountJson() => {
  'id': accountId,
  'user_id': 'u1',
  'provider': 'imap',
  'email': 'me@example.com',
  'display_name': 'Work',
  'status': 'active',
  'status_detail': null,
  'import_done': true,
  'import_progress': {'done': 5, 'total': 5},
  'last_sync_at': '2026-12-18T10:00:00Z',
  'color': null,
};

Map<String, dynamic> threadJson(
  String id,
  String subject, {
  int unread = 0,
  bool flagged = false,
  String? date,
}) => {
  'id': id,
  'subject': subject,
  'last_date': date ?? '2026-12-18T09:00:00Z',
  'snippet': 'Snippet of $subject',
  'participants': ['Alice Rossi', 'Bob'],
  'message_count': 2,
  'unread_count': unread,
  'flagged': flagged,
  'has_attachments': false,
  'account_ids': [accountId],
  'avatar_addr': 'alice@example.org',
  'avatar_name': 'Alice Rossi',
};

http.Response jsonResponse(Object body, [int status = 200]) => http.Response(
  jsonEncode(body),
  status,
  headers: {'content-type': 'application/json'},
);

typedef Handler = FutureOr<http.Response> Function(http.Request req);

/// Records requests and dispatches them to [handler].
class RecordingClient extends MockClient {
  RecordingClient(Handler handler, this.requests)
    : super((req) async {
        requests.add(req);
        return handler(req);
      });
  final List<http.Request> requests;
}

class SilentSse implements SseClient {
  final controllers = <StreamController<SseFrame>>[];
  @override
  Stream<SseFrame> connect(Uri url) {
    final c = StreamController<SseFrame>();
    controllers.add(c);
    return c.stream;
  }
}

Future<void> pumpApp(
  WidgetTester tester, {
  required Handler handler,
  List<http.Request>? requests,
  Map<String, String>? stored,
  Size size = const Size(1400, 900),
  List<Override> overrides = const [],
  SilentSse? sse,
  OfflineStore? offline,
  Map<String, Object> initialPrefs = const {},
  DesktopApp? desktop,
}) async {
  SharedPreferences.setMockInitialValues(initialPrefs);
  final prefs = await SharedPreferences.getInstance();
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    ProviderScope(
      retry: noRetry,
      observers: [loadFailures],
      overrides: [
        sharedPreferencesProvider.overrideWithValue(prefs),
        httpClientProvider.overrideWithValue(
          RecordingClient(handler, requests ?? []),
        ),
        credentialStoreProvider.overrideWithValue(
          MemoryCredentialStore(stored),
        ),
        sseClientProvider.overrideWithValue(sse ?? SilentSse()),
        // As in the browser; tests run on a computer.
        desktopAppProvider.overrideWithValue(desktop),
        offlineStoreProvider.overrideWithValue(offline),
        deviceZoneProvider.overrideWithValue(() async => null),
        htmlRenderingEnabledProvider.overrideWithValue(false),
        ...overrides,
      ],
      child: const MailmuxApp(),
    ),
  );
  await settle(tester);
}

/// pumpAndSettle can spin forever on indeterminate indicators; pump a bit.
Future<void> settle(WidgetTester tester, [int frames = 20]) async {
  for (var i = 0; i < frames; i++) {
    await tester.pump(const Duration(milliseconds: 50));
  }
}

Finder textContaining(String s) => find.byWidgetPredicate((w) {
  if (w is Text) return (w.data ?? w.textSpan?.toPlainText() ?? '').contains(s);
  if (w is RichText) return w.text.toPlainText().contains(s);
  return false;
});

Map<String, dynamic> draftJson(
  String id, {
  int revision = 1,
  List<String> to = const [],
  String subject = '',
  String text = '',
  String? account = accountId,
  String? inReplyTo,
}) => {
  'id': id,
  'account_id': account,
  'revision': revision,
  'created_at': '2026-12-18T09:00:00Z',
  'updated_at': '2026-12-18T09:30:00Z',
  'to': to,
  'cc': <String>[],
  'bcc': <String>[],
  'subject': subject,
  'text': text,
  'html': null,
  'in_reply_to_message': inReplyTo,
};

/// Records enable/disable calls instead of touching a browser or device.
class FakeDevicePush implements DevicePush {
  FakeDevicePush({
    this.isSupported = true,
    this.enabled = false,
    this.failWith,
    this.apps = const [],
  });
  final List<PushApp> apps;
  PushApp? picked;

  @override
  final bool isSupported;
  bool enabled;
  PushSetupException? failWith;
  int enableCalls = 0;
  int disableCalls = 0;

  @override
  Future<bool> isEnabled() async => enabled;

  @override
  Future<void> enable(MailmuxApi api, {ChoosePushApp? choose}) async {
    enableCalls++;
    final f = failWith;
    if (f != null) throw f;
    if (apps.length > 1 && choose != null) {
      picked = await choose(apps);
      if (picked == null) throw const PushSetupException(PushFailure.cancelled);
    }
    enabled = true;
  }

  @override
  Future<void> disable(MailmuxApi api) async {
    disableCalls++;
    enabled = false;
  }
}

/// SharedPreferences entries that hold [doc] as the signed-in test user's
/// cached synced preferences (`meJson()` is user u1).
Map<String, Object> cachedPrefs(Map<String, dynamic> doc) => {
  'ui_prefs_cache:u1': jsonEncode({'revision': 1, 'doc': doc}),
};

/// Writes down what the device would show.
class FakeTray implements NoticeTray {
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

/// Opens the settings and there the page behind the row [name], a
/// `SettingsPage`.
Future<void> openSettingsPage(WidgetTester tester, String name) async {
  await tester.tap(find.text('Settings').first);
  await settle(tester);
  final row = find.byKey(Key('settings.page.$name'));
  await tester.ensureVisible(row);
  await settle(tester);
  await tester.tap(row);
  await settle(tester);
}
