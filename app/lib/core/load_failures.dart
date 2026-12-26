import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show ProviderBase;

import 'api/api_error.dart';

final loadFailures = LoadFailures();

/// Remembers what could not be loaded because the server was away, to load it
/// when the server is back, whatever page shows it.
final class LoadFailures extends ProviderObserver {
  final _failed = <ProviderBase<Object?>>{};

  @override
  void providerDidFail(
    ProviderObserverContext context,
    Object error,
    StackTrace stackTrace,
  ) {
    if (error is NetworkException) _failed.add(context.provider);
  }

  void retry(ProviderContainer container) {
    final failed = _failed.toList();
    _failed.clear();
    failed.forEach(container.invalidate);
  }
}
