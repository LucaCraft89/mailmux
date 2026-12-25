import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'browser_login_io.dart'
    if (dart.library.js_interop) 'browser_login_web.dart'
    as impl;

/// What the page in the browser says when it is done.
typedef DonePage = ({String title, String text});

/// The app's side: signs in through the browser, where passkeys, single
/// sign-on and password managers work.
abstract class BrowserLogin {
  bool get supported;

  /// Opens the page made for the way back, and waits for the code. Null when
  /// [cancel]led; throws [BrowserNotOpened] when there is no browser.
  Future<String?> ask(
    Uri Function(String to) page, {
    required String state,
    required DonePage done,
  });
  void cancel();

  /// A way back that came while the app was not running.
  Future<({String code, String state})?> takeReturn();
}

class BrowserNotOpened implements Exception {
  const BrowserNotOpened();
}

/// The browser's side: an app on this device sent the user here.
class AppRequest {
  const AppRequest({
    required this.challenge,
    required this.state,
    required this.to,
    required this.device,
  });
  final String challenge;
  final String state;
  final String to;

  /// What the app calls itself.
  final String device;

  static const scheme = 'io.github.lucacraft89.mailmux';

  Map<String, String> toQuery() => {
    'challenge': challenge,
    'state': state,
    'to': to,
    'device': device,
  };

  /// Null unless the way back leads to this device: to the app itself, or to
  /// a port where it listens.
  static AppRequest? parse(String query) {
    final Map<String, String> q;
    try {
      q = Uri.splitQueryString(query);
    } on ArgumentError {
      return null;
    } on FormatException {
      return null;
    }
    final to = q['to'] ?? '';
    final port = RegExp(r'^\d{4,5}$').hasMatch(to) ? int.parse(to) : 0;
    if (to != 'app' && (port < 1024 || port > 65535)) return null;
    final challenge = q['challenge'] ?? '';
    final state = q['state'] ?? '';
    if (challenge.length != 43 || state.isEmpty) return null;
    return AppRequest(
      challenge: challenge,
      state: state,
      to: to,
      device: q['device'] ?? '',
    );
  }

  /// Where the browser takes the code.
  Uri back(String code) {
    final q = {'code': code, 'state': state};
    return to == 'app'
        ? Uri(scheme: scheme, host: 'signed-in', queryParameters: q)
        : Uri(
            scheme: 'http',
            host: '127.0.0.1',
            port: int.parse(to),
            path: '/',
            queryParameters: q,
          );
  }
}

abstract class AppRequestLink {
  /// Stays until [done], also through a sign-in at an identity provider.
  AppRequest? get pending;
  void done();
  void leave(Uri to);
}

/// Call before the app starts: Flutter takes the address for a route.
void captureAppRequest() => impl.capture();

final browserLoginProvider = Provider<BrowserLogin>((_) => impl.browserLogin());
final appRequestProvider = Provider<AppRequestLink>((_) => impl.appRequest());
