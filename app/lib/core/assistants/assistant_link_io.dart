import 'assistant_link.dart';

void capture() {}

AssistantLink assistantLink() => const _NoLink();

/// Assistants open a browser, never this app.
class _NoLink implements AssistantLink {
  const _NoLink();
  @override
  String? get pending => null;
  @override
  void done() {}
  @override
  void leave(String url) => throw UnsupportedError('');
}
