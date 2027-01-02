import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import 'mail_controllers.dart';

/// Asks for the user's note on a conversation and keeps it.
Future<void> editNote(
  BuildContext context,
  WidgetRef ref, {
  required String threadId,
  required String note,
}) async {
  final container = ProviderScope.containerOf(context, listen: false);
  final saved = await showDialog<bool>(
    context: context,
    // What was written is not lost to a tap beside it.
    barrierDismissible: false,
    builder: (_) => _NoteDialog(threadId: threadId, note: note),
  );
  if (saved != true) return;
  container.invalidate(threadMessagesProvider(threadId));
  await container
      .read(threadListProvider(container.read(selectedViewProvider)).notifier)
      .refresh();
}

class _NoteDialog extends ConsumerStatefulWidget {
  const _NoteDialog({required this.threadId, required this.note});

  final String threadId;
  final String note;

  @override
  ConsumerState<_NoteDialog> createState() => _NoteDialogState();
}

class _NoteDialogState extends ConsumerState<_NoteDialog> {
  late final _text = TextEditingController(text: widget.note);
  bool _busy = false;

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  Future<void> _save(String note) async {
    final l = context.l10n;
    final toasts = context.toasts;
    setState(() => _busy = true);
    try {
      await ref.read(apiProvider).setNote(widget.threadId, note);
      if (mounted) Navigator.pop(context, true);
    } on ApiException catch (e) {
      toasts.error(describeError(l, e), key: const Key('note.error'));
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    return AlertDialog(
      key: const Key('note.dialog'),
      title: Text(l.noteTitle),
      content: SizedBox(
        width: 480,
        child: TextField(
          key: const Key('note.text'),
          controller: _text,
          autofocus: true,
          minLines: 3,
          maxLines: 10,
          maxLength: 10000,
          // The counter only says something near the end.
          buildCounter: (
            _, {
            required currentLength,
            required isFocused,
            maxLength,
          }) => currentLength < 9000 ? null : Text('$currentLength/$maxLength'),
          textCapitalization: TextCapitalization.sentences,
          inputFormatters: [FilteringTextInputFormatter.deny('\u0000')],
          decoration: InputDecoration(
            border: const OutlineInputBorder(),
            helperText: l.noteHint,
            helperMaxLines: 3,
          ),
        ),
      ),
      actions: [
        if (widget.note.isNotEmpty)
          TextButton(
            key: const Key('note.delete'),
            onPressed: _busy ? null : () => _save(''),
            child: Text(l.delete),
          ),
        TextButton(
          onPressed: _busy ? null : () => Navigator.pop(context),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('note.save'),
          onPressed: _busy ? null : () => _save(_text.text.trim()),
          child: Text(l.save),
        ),
      ],
    );
  }
}

/// The note, above the messages of its conversation.
class NoteCard extends ConsumerWidget {
  const NoteCard({required this.threadId, required this.note, super.key});

  final String threadId;
  final String note;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    return Card.filled(
      key: const Key('note.card'),
      margin: const EdgeInsets.only(bottom: 8),
      color: cs.tertiaryContainer,
      clipBehavior: Clip.antiAlias,
      child: Tooltip(
        message: l.noteEdit,
        child: InkWell(
          onTap: () => editNote(context, ref, threadId: threadId, note: note),
          child: Padding(
            padding: const EdgeInsets.all(12),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              spacing: 12,
              children: [
                Icon(
                  Icons.sticky_note_2_outlined,
                  size: 20,
                  color: cs.onTertiaryContainer,
                ),
                Expanded(
                  child: Text(
                    note,
                    maxLines: 8,
                    overflow: TextOverflow.ellipsis,
                    style: Theme.of(context).textTheme.bodyMedium
                        ?.copyWith(color: cs.onTertiaryContainer),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
