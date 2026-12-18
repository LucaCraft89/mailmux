import 'dart:async';
import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:mailmux/app.dart';
import 'package:mailmux/core/providers.dart';
import 'package:mailmux/core/sse/sse_client.dart';
import 'package:mailmux/core/storage/credential_store.dart';
import 'package:mailmux/features/theme/theme_controller.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

const accountId = '01a28a65-45b3-7668-96f1-1906008fe8c1';

Map<String, dynamic> meJson({bool totp = false}) => {
      'id': 'u1',
      'email': 'me@example.com',
      'display_name': 'Me',
      'role': 'admin',
      'totp_enabled': totp,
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

Map<String, dynamic> threadJson(String id, String subject, {int unread = 0, bool flagged = false, String? date}) => {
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
    };

http.Response jsonResponse(Object body, [int status = 200]) =>
    http.Response(jsonEncode(body), status, headers: {'content-type': 'application/json'});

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
}) async {
  SharedPreferences.setMockInitialValues({});
  final prefs = await SharedPreferences.getInstance();
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(ProviderScope(
    retry: noRetry,
    overrides: [
      sharedPreferencesProvider.overrideWithValue(prefs),
      httpClientProvider.overrideWithValue(RecordingClient(handler, requests ?? [])),
      credentialStoreProvider.overrideWithValue(MemoryCredentialStore(stored)),
      sseClientProvider.overrideWithValue(SilentSse()),
      htmlRenderingEnabledProvider.overrideWithValue(false),
    ],
    child: const MailmuxApp(),
  ));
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
