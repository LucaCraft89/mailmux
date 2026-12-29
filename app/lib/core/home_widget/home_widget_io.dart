import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:crypto/crypto.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:path_provider/path_provider.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../api/api_client.dart';
import '../api/api_error.dart';
import '../api/models.dart';
import '../push/device_push.dart' show openNotice;
import '../push/push_strings.dart' show deviceStrings;
import 'home_widget.dart';

const _channel = MethodChannel('mailmux/home_widget');

final HomeWidget? _widget = Platform.isAndroid ? AndroidHomeWidget() : null;

HomeWidget? homeWidget() => _widget;

void startHomeWidget() {
  if (!Platform.isAndroid) return;
  Future<void> take() async {
    final opened = await _channel.invokeMethod<String>('opened');
    openNotice(opened);
  }

  _channel.setMethodCallHandler((_) => take());
  unawaited(take());
}

/// `MailWidget.kt` draws it.
class AndroidHomeWidget implements HomeWidget {
  static const _tabs = 'home_widget.tabs';
  static const _most = 25;
  static const _patience = Duration(seconds: 20);

  /// How long the picture of a sender, or that there is none, is kept.
  static const _fresh = Duration(days: 7);

  bool _busy = false;
  Future<bool> Function()? _next;

  /// One at a time: of those that come meanwhile, only the last is done.
  @override
  Future<bool> refresh(MailmuxApi api, {bool? tabs}) async {
    if (_busy) {
      _next = () => refresh(api, tabs: tabs);
      return true;
    }
    _busy = true;
    var done = true;
    try {
      await _refresh(api, tabs);
    } on UnauthorizedException {
      await clear();
    } catch (e) {
      // Offline, or no widget here: it stays as it is.
      debugPrint('home screen widget: $e');
      done = false;
    } finally {
      _busy = false;
    }
    final next = _next;
    _next = null;
    return await next?.call() ?? done;
  }

  Future<void> _refresh(MailmuxApi api, bool? tabs) async {
    final prefs = await SharedPreferences.getInstance();
    if (tabs == null) {
      await prefs.reload();
    } else if (tabs != prefs.getBool(_tabs)) {
      await prefs.setBool(_tabs, tabs);
    }
    if (await _channel.invokeMethod<bool>('there') != true) return;
    final split = tabs ?? prefs.getBool(_tabs) ?? true;
    final (threads, counts) = await (
      api.threads(
        role: 'inbox',
        category: split ? 'primary' : null,
        limit: _most,
      ),
      api.unread(),
    ).wait.timeout(_patience);
    final unread = split ? counts.categories['primary'] ?? 0 : counts.total;
    final folder = Directory(
      '${(await getApplicationSupportDirectory()).path}/home_widget',
    );
    await folder.create(recursive: true);

    File file(ThreadSummary t) => File(
      '${folder.path}/${sha256.convert(utf8.encode('${_verified(t)} ${t.avatarAddr}'))}',
    );
    Future<void> show() async {
      final mail = homeWidgetMail(
        threads,
        unread: unread,
        l: deviceStrings(),
        picture: (t) {
          final f = file(t);
          // An empty one: there is no picture.
          return f.existsSync() && f.lengthSync() > 0 ? f.path : null;
        },
      );
      await _channel.invokeMethod<void>('show', mail);
    }

    await show();
    final old = DateTime.now().subtract(_fresh);
    await for (final f in folder.list()) {
      if ((await f.stat()).modified.isBefore(old)) await f.delete();
    }
    final missing = {
      for (final t in threads)
        if (t.avatarAddr.isNotEmpty && !file(t).existsSync()) file(t).path: t,
    };
    if (missing.isEmpty) return;
    final got = await Future.wait([
      for (final MapEntry(key: path, value: t) in missing.entries)
        _picture(api, t, File(path)),
    ]);
    if (got.contains(true)) await show();
  }

  static bool _verified(ThreadSummary t) => t.avatarVerified && !t.risky;

  Future<bool> _picture(MailmuxApi api, ThreadSummary t, File to) async {
    try {
      final png = await api
          .avatar(t.avatarAddr, verified: _verified(t))
          .timeout(_patience);
      // Whole or not at all: another engine may be reading.
      final part = File('${to.path}.$pid.${identityHashCode(to)}');
      await part.writeAsBytes(png ?? const []);
      await part.rename(to.path);
      return png != null;
    } catch (_) {
      return false;
    }
  }

  @override
  Future<void> clear() async {
    try {
      await _channel.invokeMethod<void>('show', '');
      final folder = Directory(
        '${(await getApplicationSupportDirectory()).path}/home_widget',
      );
      if (await folder.exists()) await folder.delete(recursive: true);
    } catch (e) {
      debugPrint('home screen widget: $e');
    }
  }

  @override
  Future<bool> canAdd() async =>
      await _channel.invokeMethod<bool>('can_add') ?? false;

  @override
  Future<void> add() => _channel.invokeMethod<void>('add');
}
