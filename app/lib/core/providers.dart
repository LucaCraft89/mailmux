import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:http/http.dart' as http;

import 'sse/sse_client.dart';
import 'storage/credential_store.dart';

/// Low-level dependencies, overridden in tests.
final httpClientProvider = Provider<http.Client>((ref) {
  final c = http.Client();
  ref.onDispose(c.close);
  return c;
});

final credentialStoreProvider = Provider<CredentialStore>(
  (ref) => CredentialStore.platform(),
);

final sseClientProvider = Provider<SseClient>((ref) => SseClient.platform());

/// Whether HTML mail may be rendered in a platform web view / iframe. Tests
/// override it with false to get the plain-text fallback.
final htmlRenderingEnabledProvider = Provider<bool>((ref) => true);
