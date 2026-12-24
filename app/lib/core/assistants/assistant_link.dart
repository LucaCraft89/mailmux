import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'assistant_link_io.dart'
    if (dart.library.js_interop) 'assistant_link_web.dart'
    as impl;

/// An AI assistant sent the browser here to ask for access.
abstract class AssistantLink {
  /// The request to decide on; it stays until [done], also through a
  /// sign-in at an identity provider.
  String? get pending;
  void done();

  /// Goes back to the assistant.
  void leave(String url);
}

/// Call before the app starts: Flutter takes the address for a route.
void captureAssistantRequest() => impl.capture();

final assistantLinkProvider = Provider<AssistantLink>(
  (_) => impl.assistantLink(),
);
