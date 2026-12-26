import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../../core/widgets/loading.dart';

/// Files make a message long; the headers and the text come first.
const _shownBytes = 200 << 10;

final _sourceProvider = FutureProvider.autoDispose.family<Uint8List, String>(
  (ref, id) => ref.watch(apiProvider).messageRaw(id),
);

/// A message as it came, headers first.
class SourceScreen extends ConsumerWidget {
  const SourceScreen({
    required this.messageId,
    required this.onSave,
    super.key,
  });

  final String messageId;
  final VoidCallback onSave;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final raw = ref.watch(_sourceProvider(messageId));
    final bytes = raw.value;
    final cut = bytes != null && bytes.length > _shownBytes;
    final text = bytes == null
        ? ''
        : utf8
              .decode(
                cut ? Uint8List.sublistView(bytes, 0, _shownBytes) : bytes,
                allowMalformed: true,
              )
              .replaceAll('\r\n', '\n');
    final lines = text.split('\n');
    final body = lines.indexOf('');
    final style = TextStyle(
      fontFamily: 'monospace',
      fontFamilyFallback: const ['Consolas', 'Menlo', 'Courier New'],
      fontSize: 13,
      height: 1.4,
      color: cs.onSurface,
    );
    return Scaffold(
      appBar: AppBar(
        title: Text(l.viewSource),
        actions: [
          IconButton(
            key: const Key('source.copy'),
            tooltip: l.copy,
            icon: const Icon(Icons.copy_outlined),
            onPressed: bytes == null
                ? null
                : () async {
                    final toasts = context.toasts;
                    await Clipboard.setData(ClipboardData(text: text));
                    toasts.show(l.copied);
                  },
          ),
          IconButton(
            key: const Key('source.save'),
            tooltip: l.saveOriginal,
            icon: const Icon(Icons.download_outlined),
            onPressed: onSave,
          ),
        ],
      ),
      body: switch (raw) {
        AsyncData() => SelectionArea(
          child: ListView.builder(
            padding: const EdgeInsets.all(16),
            itemCount: lines.length + (cut ? 1 : 0),
            itemBuilder: (context, i) {
              if (i == lines.length) {
                return Padding(
                  padding: const EdgeInsets.only(top: 16),
                  child: Text(l.sourceCut),
                );
              }
              final line = lines[i];
              final colon = line.indexOf(':');
              final name =
                  (body < 0 || i < body) &&
                      colon > 0 &&
                      !line.startsWith(RegExp(r'\s'))
                  ? colon + 1
                  : 0;
              return Text.rich(
                TextSpan(
                  children: [
                    TextSpan(
                      text: line.substring(0, name),
                      style: TextStyle(
                        color: cs.primary,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                    TextSpan(text: line.substring(name)),
                  ],
                ),
                style: style,
              );
            },
          ),
        ),
        AsyncError(:final error) => Center(
          child: Padding(
            padding: const EdgeInsets.all(24),
            child: Text(
              error is ApiException
                  ? describeError(l, error)
                  : l.errorUnexpected,
              textAlign: TextAlign.center,
            ),
          ),
        ),
        _ => const Loading(),
      },
    );
  }
}
