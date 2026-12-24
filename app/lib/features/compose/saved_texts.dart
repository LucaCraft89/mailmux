import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/json.dart';
import '../../core/prefs/ui_prefs.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';

const _path = ['texts'];
const _maxText = 4000;

/// All of them together: the synced preferences hold 64 kB, for everything.
const _maxAll = 24 * 1024;

/// A text the user writes often, in Markdown. Synced (`texts.{id}`).
typedef SavedText = ({String id, String name, String text});

/// By name.
final savedTextsProvider = Provider<List<SavedText>>((ref) {
  final v = ref.watch(uiPrefsProvider.select((p) => p.at(_path)));
  return [
    for (final e in asJson(v).entries)
      (
        id: e.key,
        name: jString(asJson(e.value), 'name'),
        text: jString(asJson(e.value), 'text'),
      ),
  ]..sort((a, b) => a.name.toLowerCase().compareTo(b.name.toLowerCase()));
});

int _size(SavedText t) => utf8.encode(t.name + t.text).length;

/// The text the user picks, null for none.
Future<String?> pickSavedText(BuildContext context) => showDialog<String>(
  context: context,
  builder: (context) => Consumer(
    builder: (context, ref, _) {
      final l = context.l10n;
      return AlertDialog(
        title: Text(l.savedTexts),
        contentPadding: const EdgeInsets.symmetric(vertical: 16),
        content: SizedBox(
          width: 480,
          child: ListView(
            shrinkWrap: true,
            children: [
              for (final t in ref.watch(savedTextsProvider))
                ListTile(
                  key: Key('text.${t.id}'),
                  contentPadding: const EdgeInsets.symmetric(horizontal: 24),
                  title: Text(t.name),
                  subtitle: Text(
                    t.text.replaceAll(RegExp(r'\s+'), ' '),
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                  ),
                  onTap: () => Navigator.pop(context, t.text),
                ),
            ],
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: Text(l.cancel),
          ),
        ],
      );
    },
  ),
);

/// Adds, changes and removes them.
class SavedTextsScreen extends ConsumerWidget {
  const SavedTextsScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final all = ref.watch(savedTextsProvider);
    void open([SavedText? t]) =>
        Navigator.of(context)
            .push(MaterialPageRoute<void>(builder: (_) => _TextEditor(t)));
    return Scaffold(
      appBar: AppBar(title: Text(l.savedTexts)),
      floatingActionButton: FloatingActionButton.extended(
        key: const Key('texts.add'),
        onPressed: open,
        icon: const Icon(Icons.add),
        label: Text(l.savedTextNew),
      ),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 760),
          child: ListView(
            padding: const EdgeInsets.fromLTRB(16, 16, 16, 96),
            children: [
              if (all.isEmpty)
                Padding(
                  padding: const EdgeInsets.all(24),
                  child: Text(l.savedTextsEmpty, textAlign: TextAlign.center),
                ),
              for (final t in all)
                Card.outlined(
                  clipBehavior: Clip.antiAlias,
                  child: ListTile(
                    key: Key('text.${t.id}'),
                    title: Text(t.name),
                    subtitle: Text(
                      t.text.replaceAll(RegExp(r'\s+'), ' '),
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                    ),
                    trailing: const Icon(Icons.chevron_right),
                    onTap: () => open(t),
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }
}

class _TextEditor extends ConsumerStatefulWidget {
  const _TextEditor(this.was);
  final SavedText? was;

  @override
  ConsumerState<_TextEditor> createState() => _TextEditorState();
}

class _TextEditorState extends ConsumerState<_TextEditor> {
  late final _name = TextEditingController(text: widget.was?.name);
  late final _text = TextEditingController(text: widget.was?.text);

  @override
  void dispose() {
    _name.dispose();
    _text.dispose();
    super.dispose();
  }

  void _set(String id, Json? value) =>
      ref.read(uiPrefsProvider.notifier).set(_path, {id: value});

  void _save() {
    final t = (
      id:
          widget.was?.id ??
          DateTime.now().microsecondsSinceEpoch.toRadixString(36),
      name: _name.text.trim(),
      text: _text.text.trim(),
    );
    final others = ref.read(savedTextsProvider).where((o) => o.id != t.id);
    if (others.fold(_size(t), (n, o) => n + _size(o)) > _maxAll) {
      context.toasts.error(context.l10n.savedTextsFull);
      return;
    }
    _set(t.id, {'name': t.name, 'text': t.text});
    Navigator.pop(context);
  }

  /// Can be taken back, so it does not ask.
  void _delete(SavedText was) {
    final l = context.l10n;
    final prefs = ref.read(uiPrefsProvider.notifier);
    _set(was.id, null);
    context.toasts.show(
      l.savedTextDeleted(was.name),
      action: ToastAction(
        l.undo,
        () => prefs.set(_path, {
          was.id: {'name': was.name, 'text': was.text},
        }),
      ),
    );
    Navigator.pop(context);
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    return ListenableBuilder(
      listenable: Listenable.merge([_name, _text]),
      builder: (context, _) => Scaffold(
        appBar: AppBar(
          title: Text(widget.was == null ? l.savedTextNew : l.savedText),
          actions: [
            if (widget.was case final was?)
              IconButton(
                key: const Key('text.delete'),
                tooltip: l.delete,
                onPressed: () => _delete(was),
                icon: const Icon(Icons.delete_outline),
              ),
            Padding(
              padding: const EdgeInsets.only(right: 12),
              child: FilledButton(
                key: const Key('text.save'),
                onPressed:
                    _name.text.trim().isEmpty || _text.text.trim().isEmpty
                    ? null
                    : _save,
                child: Text(l.save),
              ),
            ),
          ],
        ),
        body: Center(
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 760),
            child: ListView(
              padding: const EdgeInsets.all(16),
              children: [
                TextField(
                  key: const Key('text.name'),
                  controller: _name,
                  maxLength: 60,
                  textCapitalization: TextCapitalization.sentences,
                  decoration: InputDecoration(
                    labelText: l.savedTextName,
                    counterText: '',
                  ),
                ),
                const SizedBox(height: 16),
                TextField(
                  key: const Key('text.text'),
                  controller: _text,
                  minLines: 6,
                  maxLines: null,
                  maxLength: _maxText,
                  buildCounter:
                      (
                        _, {
                        required currentLength,
                        required isFocused,
                        maxLength,
                      }) => currentLength > _maxText - 400
                      ? Text('$currentLength/$maxLength')
                      : null,
                  keyboardType: TextInputType.multiline,
                  textCapitalization: TextCapitalization.sentences,
                  decoration: InputDecoration(
                    labelText: l.savedText,
                    alignLabelWithHint: true,
                  ),
                ),
                const SizedBox(height: 8),
                Text(
                  l.signatureHelp('{name}', '{email}', '{date}'),
                  style: t.textTheme.bodySmall?.copyWith(
                    color: t.colorScheme.onSurfaceVariant,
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
