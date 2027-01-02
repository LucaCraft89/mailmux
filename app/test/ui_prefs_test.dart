import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/prefs/ui_prefs.dart';
import 'package:mailmux/core/offline/offline_cache.dart';
import 'package:mailmux/core/providers.dart';
import 'package:mailmux/core/storage/credential_store.dart';
import 'package:mailmux/features/auth/session_controller.dart';
import 'package:mailmux/features/compose/outbox.dart';
import 'package:mailmux/features/theme/theme_controller.dart';
import 'package:mailmux/features/theme/theme_settings.dart';
import 'package:material_ui/material_ui.dart' show ThemeMode;
import 'package:shared_preferences/shared_preferences.dart';

import 'helpers/fakes.dart';

/// A fake server holding one preferences document.
class PrefsServer {
  int revision = 0;
  Map<String, dynamic> doc = {};
  bool offline = false;
  final patches = <Map<String, dynamic>>[];

  http.Response handle(http.Request req) {
    if (offline && req.url.path == '/api/v1/prefs') {
      throw http.ClientException('offline');
    }
    return switch ((req.method, req.url.path)) {
      (_, '/api/v1/setup') => jsonResponse({'needs_setup': false}),
      (_, '/api/v1/auth/me') => jsonResponse(meJson()),
      ('GET', '/api/v1/prefs') => jsonResponse({
        'revision': revision,
        'doc': doc,
      }),
      ('PATCH', '/api/v1/prefs') => _patch(
        jsonDecode(req.body) as Map<String, dynamic>,
      ),
      _ => jsonResponse({'error': 'not found'}, 404),
    };
  }

  http.Response _patch(Map<String, dynamic> p) {
    patches.add(p);
    doc = mergePatch(doc, p) as Map<String, dynamic>;
    revision++;
    return jsonResponse({'revision': revision, 'doc': doc});
  }
}

Future<ProviderContainer> start(
  PrefsServer server, [
  Map<String, Object> local = const {},
  Future<String?> Function()? zone,
]) async {
  SharedPreferences.setMockInitialValues(local);
  final prefs = await SharedPreferences.getInstance();
  final c = ProviderContainer(
    overrides: [
      sharedPreferencesProvider.overrideWithValue(prefs),
      credentialStoreProvider.overrideWithValue(
        MemoryCredentialStore({
          'server_url': 'https://mail.example.com',
          'session_token': 'tok',
        }),
      ),
      offlineStoreProvider.overrideWithValue(null),
      deviceZoneProvider.overrideWithValue(zone ?? () async => null),
      sseClientProvider.overrideWithValue(SilentSse()),
      httpClientProvider.overrideWithValue(
        RecordingClient((r) async => server.handle(r), []),
      ),
    ],
  );
  c.listen(uiPrefsProvider, (_, _) {});
  for (var i = 0; i < 50; i++) {
    if (c.read(uiPrefsProvider).loaded) break;
    await Future<void>.delayed(const Duration(milliseconds: 10));
  }
  expect(c.read(sessionProvider).phase, SessionPhase.loggedIn);
  return c;
}

Future<void> idle() => Future<void>.delayed(const Duration(milliseconds: 30));

void main() {
  test('merge patch removes nulls and merges objects', () {
    expect(
      mergePatch(
        {
          'a': {'b': 1, 'c': 2},
          'x': 1,
        },
        {
          'a': {'b': null, 'd': 3},
          'x': null,
        },
      ),
      {
        'a': {'c': 2, 'd': 3},
      },
    );
  });

  test('a change shows at once and is sent as a merge patch', () async {
    final server = PrefsServer()
      ..revision = 3
      ..doc = {
        'appearance': {'theme_mode': 'dark'},
      };
    final c = await start(server);
    expect(c.read(themeSettingsProvider).themeMode, ThemeMode.dark);
    final f = c.read(undoSendSecsProvider.notifier).set(5);
    expect(c.read(undoSendSecsProvider), 5);
    await f;
    expect(server.patches, [
      {
        'sending': {'undo_secs': 5},
      },
    ]);
    expect(c.read(uiPrefsProvider).revision, 4);
  });

  test('the server learns where the user is, once a place', () async {
    var here = 'Europe/Rome';
    final server = PrefsServer()
      ..revision = 1
      ..doc = {'time_zone': 'Europe/Rome'};
    final c = await start(server, const {}, () async => here);
    await idle();
    expect(server.patches, isEmpty);

    // Another device is somewhere else: no quarrel about it.
    server
      ..revision = 2
      ..doc = {'time_zone': 'Asia/Tokyo'};
    c.read(uiPrefsProvider.notifier).onRemoteRevision(2);
    await idle();
    expect(server.patches, isEmpty);

    here = 'Europe/London';
    await c.read(uiPrefsProvider.notifier).refresh();
    await idle();
    expect(server.patches, [
      {'time_zone': 'Europe/London'},
    ]);
  });

  test('changes made offline are kept and sent on reconnect', () async {
    final server = PrefsServer()..revision = 1;
    final c = await start(server);
    server.offline = true;
    await c.read(undoSendSecsProvider.notifier).set(20);
    await c
        .read(themeSettingsProvider.notifier)
        .update((t) => t.copyWith(density: AppDensity.compact));
    expect(c.read(undoSendSecsProvider), 20);
    expect(server.patches, isEmpty);
    server.offline = false;
    await c.read(uiPrefsProvider.notifier).refresh();
    expect(server.patches.single['sending'], {'undo_secs': 20});
    expect((server.patches.single['appearance'] as Map)['density'], 'compact');
  });

  test('first sync adopts the settings this device had before', () async {
    final server = PrefsServer();
    final c = await start(server, {
      'undo_send_secs': 30,
      'default_body_format': 'plain',
      'theme_settings': jsonEncode(
        const ThemeSettings(themeMode: ThemeMode.light).toJson(),
      ),
    });
    await idle();
    expect(server.doc['sending'], {'undo_secs': 30, 'format': 'plain'});
    expect((server.doc['appearance'] as Map)['theme_mode'], 'light');
    expect(c.read(undoSendSecsProvider), 30);
  });

  test(
    'a change elsewhere is fetched; appearance can stay per device',
    () async {
      final server = PrefsServer()..revision = 1;
      final c = await start(server);
      server
        ..revision = 2
        ..doc = {
          'appearance': {'theme_mode': 'dark'},
        };
      c.read(uiPrefsProvider.notifier).onRemoteRevision(2);
      await idle();
      expect(c.read(themeSettingsProvider).themeMode, ThemeMode.dark);

      await c.read(themeSettingsProvider.notifier).setSync(false);
      await c
          .read(themeSettingsProvider.notifier)
          .update((t) => t.copyWith(themeMode: ThemeMode.light));
      expect(c.read(themeSettingsProvider).themeMode, ThemeMode.light);
      expect(server.patches, isEmpty);
    },
  );
}
