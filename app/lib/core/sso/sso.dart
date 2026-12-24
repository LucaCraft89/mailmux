import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../features/auth/session_controller.dart';
import '../api/api_error.dart';
import '../api/models.dart';
import 'sso_io.dart' if (dart.library.js_interop) 'sso_web.dart' as impl;

/// The browser came back from the identity provider.
class SsoReturn {
  const SsoReturn({
    required this.state,
    required this.code,
    required this.key,
    required this.link,
  });
  final String state;

  /// Empty when the provider refused.
  final String code;
  final String key;

  /// Linking an account, rather than signing in with one.
  final bool link;
}

/// Leaves for the identity provider and picks up the way back.
abstract class SsoBrowser {
  bool get supported;

  /// Leaves the app.
  void leave(SsoStart start, {required bool link});

  /// The way back, once.
  SsoReturn? takeReturn();
}

/// Call before the app starts: Flutter takes the address for a route.
void captureSsoReturn() => impl.capture();

final ssoBrowserProvider = Provider<SsoBrowser>((_) => impl.ssoBrowser());

/// The identity provider to sign in through; null when there is none.
final ssoNameProvider = FutureProvider.autoDispose<String?>((ref) async {
  if (!ref.watch(ssoBrowserProvider).supported) return null;
  try {
    return await ref.watch(apiProvider).ssoName();
  } on ApiException {
    return null;
  }
});

/// How coming back from the identity provider went.
enum SsoOutcome { linked, taken, unlinked, failed }

final ssoOutcomeProvider = NotifierProvider<SsoOutcomeController, SsoOutcome?>(
  SsoOutcomeController.new,
);

class SsoOutcomeController extends Notifier<SsoOutcome?> {
  @override
  SsoOutcome? build() => null;
  void set(SsoOutcome? o) => state = o;
}
