import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../core/speech/read_aloud.dart';
import '../../core/speech/speaker.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../theme/theme_settings.dart' show Corners;
import 'quoted.dart';

/// Reads what the sender of [message] wrote, without the older mail below.
Future<void> readAloud(
  BuildContext context,
  WidgetRef ref,
  MessageRow message,
  MessageBody body,
) {
  final fold = !isForwardSubject(message.subject);
  final String text;
  if (body.html case final html?) {
    final q = fold ? quoteInHtml(html) : null;
    text = textOfHtml(
      (q == null ? html : html.replaceRange(q.start, q.end, '')).replaceAll(
        _hidden,
        '',
      ),
    );
  } else {
    final cut = fold ? quoteStartText(body.text) : null;
    text = cut == null ? body.text : body.text.substring(0, cut);
  }
  final l = context.l10n;
  final toasts = context.toasts;
  final reader = ref.read(readAloudProvider.notifier);
  return _tell(
    () => reader.start(
      message.id,
      text,
      language: Localizations.localeOf(context).languageCode,
    ),
    () => toasts.error(l.readAloudNoVoice),
  );
}

/// The preview line that newsletters hide at their start.
final _hidden = RegExp(
  r'<(div|span|p|td)\b[^>]*style="[^"]*display:\s*none[^"]*"[^>]*>.*?</\1>',
  dotAll: true,
  caseSensitive: false,
);

Future<void> _tell(Future<void> Function() run, VoidCallback noVoice) async {
  try {
    await run();
  } on NoVoice {
    noVoice();
  }
}

/// How far the reading of a message is, with its buttons.
class ReadAloudBar extends ConsumerStatefulWidget {
  const ReadAloudBar({super.key, required this.messageId});
  final String messageId;

  @override
  ConsumerState<ReadAloudBar> createState() => _ReadAloudBarState();
}

class _ReadAloudBarState extends ConsumerState<ReadAloudBar> {
  late final ReadAloud _reader;
  bool _mine = false;

  @override
  void initState() {
    super.initState();
    _reader = ref.read(readAloudProvider.notifier);
  }

  @override
  void dispose() {
    // Left the conversation, or folded the message.
    if (_mine) {
      final reader = _reader;
      Future.microtask(reader.stop);
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final now = ref.watch(readAloudProvider);
    _mine = now?.id == widget.messageId;
    if (now == null || !_mine) return const SizedBox.shrink();
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final toasts = context.toasts;
    void run(Future<void> Function() f) =>
        _tell(f, () => toasts.error(l.readAloudNoVoice));
    return Padding(
      key: Key('reading.${widget.messageId}'),
      padding: const EdgeInsets.only(bottom: 8),
      child: Material(
        color: cs.secondaryContainer,
        borderRadius: Corners.of(context, 12),
        child: Padding(
          padding: const EdgeInsetsDirectional.fromSTEB(12, 4, 4, 4),
          child: IconTheme.merge(
            data: IconThemeData(color: cs.onSecondaryContainer),
            child: Row(
              children: [
                const Icon(Icons.volume_up_outlined),
                const SizedBox(width: 12),
                Expanded(
                  child: Semantics(
                    label: l.readAloud,
                    child: LinearProgressIndicator(
                      value: (now.at + 1) / now.pieces.length,
                      color: cs.onSecondaryContainer,
                      backgroundColor: cs.onSecondaryContainer.withValues(
                        alpha: 0.2,
                      ),
                    ),
                  ),
                ),
                const SizedBox(width: 4),
                IconButton(
                  key: const Key('reading.back'),
                  tooltip: l.readAloudBack,
                  color: cs.onSecondaryContainer,
                  icon: const Icon(Icons.skip_previous),
                  onPressed: () => run(() => _reader.skip(-1)),
                ),
                IconButton(
                  key: const Key('reading.pause'),
                  tooltip: now.paused ? l.readAloudResume : l.readAloudPause,
                  color: cs.onSecondaryContainer,
                  icon: Icon(now.paused ? Icons.play_arrow : Icons.pause),
                  onPressed: () =>
                      run(now.paused ? _reader.resume : _reader.pause),
                ),
                IconButton(
                  key: const Key('reading.next'),
                  tooltip: l.readAloudNext,
                  color: cs.onSecondaryContainer,
                  icon: const Icon(Icons.skip_next),
                  onPressed: now.at + 1 == now.pieces.length
                      ? null
                      : () => run(() => _reader.skip(1)),
                ),
                IconButton(
                  key: const Key('reading.stop'),
                  tooltip: l.readAloudStop,
                  color: cs.onSecondaryContainer,
                  icon: const Icon(Icons.close),
                  onPressed: () => run(_reader.stop),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
