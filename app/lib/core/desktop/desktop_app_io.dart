import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_local_notifications/flutter_local_notifications.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../../l10n/l10n.dart';
import '../api/api_client.dart';
import '../api/api_error.dart';
import '../api/models.dart';
import '../push/device_push.dart';
import '../push/mail_notices.dart';
import '../push/push_messages.dart';
import '../push/push_strings.dart';
import 'desktop_app.dart';

const _id = 'io.github.lucacraft89.mailmux';
const _kKeepRunning = 'desktop.keep_running';
const _window = MethodChannel('mailmux/window');

/// The argument that starts the app without a window.
const backgroundArgument = '--background';

bool get _isDesktop => Platform.isLinux || Platform.isWindows;

DesktopApp? createDesktopApp(SharedPreferences prefs) =>
    _isDesktop ? NativeDesktopApp(prefs) : null;

/// Called from `main`: how the window behaves, before it is there.
Future<void> startDesktopApp(SharedPreferences prefs, List<String> args) async {
  if (!_isDesktop) return;
  final app = NativeDesktopApp(prefs);
  try {
    if (app.keepsRunning || args.contains(backgroundArgument)) {
      await app._closing(hides: true);
    }
    // The program may have moved since, as an AppImage does.
    if (await app.startsWithComputer()) await app.setStartsWithComputer(true);
  } catch (e) {
    debugPrint('desktop start failed: $e');
  }
}

class NativeDesktopApp implements DesktopApp {
  NativeDesktopApp(this._prefs, {this.autostart = const Autostart()});

  final SharedPreferences _prefs;
  final Autostart autostart;
  static final _notifications = FlutterLocalNotificationsPlugin();
  static Future<void>? _ready;

  @override
  bool get keepsRunning => _prefs.getBool(_kKeepRunning) ?? false;

  @override
  Future<void> setKeepsRunning(bool on) async {
    await _closing(hides: on);
    await _prefs.setBool(_kKeepRunning, on);
  }

  Future<void> _closing({required bool hides}) {
    final l = deviceStrings();
    return _window.invokeMethod('keepRunning', {
      'on': hides,
      // Windows: the menu of the icon beside the clock.
      'open': l.pushOpenApp,
      'quit': l.desktopQuit,
    });
  }

  @override
  Future<bool> startsWithComputer() => autostart.isOn();

  @override
  Future<void> setStartsWithComputer(bool on) => autostart.set(on);

  @override
  Future<void> show() => _window.invokeMethod('show');

  @override
  Future<void> quit() => _window.invokeMethod('quit');

  static Future<void> _start() => _ready ??= _notifications.initialize(
    settings: InitializationSettings(
      linux: LinuxInitializationSettings(
        defaultActionName: deviceStrings().pushOpenApp,
        defaultIcon: ThemeLinuxIcon(_id),
      ),
      windows: const WindowsInitializationSettings(
        appName: 'Mailmux',
        appUserModelId: _id,
        guid: '7d0b6b3e-3c0e-4e0a-9c55-6a1f0f1c8e52',
      ),
    ),
    onDidReceiveNotificationResponse: _answered,
  );

  /// Whom the buttons ask.
  static MailmuxApi? _api;

  static Future<void> _answered(NotificationResponse r) async {
    final (action, payload) = _pressed(r);
    if (action == null) {
      openNotice(payload);
      await _window.invokeMethod<void>('show');
      return;
    }
    try {
      final thread = (jsonDecode(payload!) as Map)['thread'] as String;
      switch (action) {
        case _archive:
          await _api?.threadActions([thread], ThreadOp.archive);
        case _read:
          await _api?.setThreadFlags(thread, seen: true);
      }
    } on ApiException {
      await _show(
        id: 'mailmux-failed'.hashCode & 0x7fffffff,
        title: 'Mailmux',
        body: deviceStrings().pushButtonFailed,
        payload: payload,
      );
    }
  }

  /// The button, if it was one, and the payload. Windows gives a button only
  /// what it was made with, which is both.
  static (String?, String?) _pressed(NotificationResponse r) {
    final id = r.actionId;
    if (id == null ||
        r.notificationResponseType !=
            NotificationResponseType.selectedNotificationAction) {
      return (null, r.payload);
    }
    if (!Platform.isWindows) return (id, r.payload);
    final at = id.indexOf(' ');
    return at < 0 ? (id, null) : (id.substring(0, at), id.substring(at + 1));
  }

  @override
  Future<void> notify(PushNotice notice) => _show(
    // One notice per tag: a new one replaces the last.
    id: notice.tag.hashCode & 0x7fffffff,
    title: notice.title,
    body: notice.body,
  );

  @override
  NoticeTray mail(MailmuxApi api) {
    _api = api;
    return const _DesktopTray();
  }

  static Future<void> _show({
    required int id,
    required String title,
    required String body,
    String? payload,
    Map<String, String> buttons = const {},
  }) async {
    await _start();
    await _notifications.show(
      id: id,
      title: title,
      body: body,
      payload: payload,
      notificationDetails: NotificationDetails(
        linux: LinuxNotificationDetails(
          category: LinuxNotificationCategory.emailArrived,
          actions: [
            for (final b in buttons.entries)
              LinuxNotificationAction(key: b.key, label: b.value),
          ],
        ),
        windows: WindowsNotificationDetails(
          actions: [
            for (final b in buttons.entries)
              WindowsAction(content: b.value, arguments: '${b.key} $payload'),
          ],
        ),
      ),
    );
  }

  /// Many Linux desktops read the text as markup.
  static Future<String> _plain(String text) async {
    await _start();
    final linux = _notifications
        .resolvePlatformSpecificImplementation<
          LinuxFlutterLocalNotificationsPlugin
        >();
    if (linux == null || !(await linux.getCapabilities()).bodyMarkup) {
      return text;
    }
    return const HtmlEscape(HtmlEscapeMode.element).convert(text);
  }
}

const _archive = 'archive';
const _read = 'read';

class _DesktopTray implements NoticeTray {
  const _DesktopTray();

  @override
  Future<void> show(
    MailNotice n, {
    required bool alert,
    Uint8List? avatar,
    Uint8List? picture,
  }) async {
    final l = deviceStrings();
    final subject = l.subjectOf(n.subject, n.snippet);
    await NativeDesktopApp._show(
      id: noticeId(n.threadId),
      title: n.sender,
      body: await NativeDesktopApp._plain(
        n.snippet.isEmpty ? subject : '$subject\n${n.snippet}',
      ),
      payload: noticePayload(n),
      buttons: {_archive: l.actionArchive, _read: l.actionMarkRead},
    );
  }

  @override
  Future<bool> has(String threadId) async => false;

  @override
  Future<void> cancel(String threadId) async {
    await NativeDesktopApp._start();
    await NativeDesktopApp._notifications.cancel(id: noticeId(threadId));
  }

  @override
  Future<void> group(
    List<MailNotice> all, {
    List<MailNotice> fresh = const [],
  }) async {}
}

/// Starting with the computer: an entry in `~/.config/autostart` on Linux, a
/// value under the user's `Run` key on Windows.
class Autostart {
  const Autostart({this.environment});

  /// For tests.
  final Map<String, String>? environment;

  static const _runKey = r'HKCU\Software\Microsoft\Windows\CurrentVersion\Run';

  Map<String, String> get _env => environment ?? Platform.environment;

  /// An AppImage runs from a folder that is gone after it ends.
  String get _program => _env['APPIMAGE'] ?? Platform.resolvedExecutable;

  File get _entry {
    final config = _env['XDG_CONFIG_HOME'] ?? '';
    final dir = config.isEmpty ? '${_env['HOME']}/.config' : config;
    return File('$dir/autostart/$_id.desktop');
  }

  Future<bool> isOn() async {
    if (Platform.isLinux) return _entry.exists();
    final r = await Process.run('reg', ['query', _runKey, '/v', 'Mailmux']);
    return r.exitCode == 0;
  }

  Future<void> set(bool on) async {
    if (Platform.isLinux) {
      if (on) {
        await _entry.parent.create(recursive: true);
        await _entry.writeAsString(
          '[Desktop Entry]\nType=Application\nName=Mailmux\nIcon=$_id\n'
          'Exec=${desktopQuote(_program)} $backgroundArgument\n'
          'Terminal=false\n',
        );
      } else if (await _entry.exists()) {
        await _entry.delete();
      }
      return;
    }
    final r = await Process.run('reg', [
      if (on) ...[
        'add', _runKey, '/v', 'Mailmux', '/t', 'REG_SZ', //
        '/d', '"$_program" $backgroundArgument', '/f',
      ] else ...[
        'delete', _runKey, '/v', 'Mailmux', '/f', //
      ],
    ]);
    if (on && r.exitCode != 0) {
      throw ProcessException('reg', const [], '${r.stderr}', r.exitCode);
    }
  }
}

/// A path as an `Exec=` line takes it: quoted, and escaped once for the
/// quotes and once for the file.
@visibleForTesting
String desktopQuote(String path) {
  final quoted = path.replaceAllMapped(RegExp(r'["`$\\]'), (m) => '\\${m[0]}');
  return '"${quoted.replaceAll(r'\', r'\\').replaceAll('%', '%%')}"';
}
