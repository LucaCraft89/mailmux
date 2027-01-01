import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/json.dart';
import '../../core/prefs/ui_prefs.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../../core/widgets/page_column.dart';

const _path = ['texts'];
const _maxText = 4000;

/// All of them together: the synced preferences hold 64 kB, for everything.
const _maxAll = 24 * 1024;

/// A text the user writes often, in Markdown, with a subject for new
/// messages (or none). Synced (`texts.{id}`).
typedef SavedText = ({String id, String name, String subject, String text});

/// By name.
final savedTextsProvider = Provider<List<SavedText>>((ref) {
  final v = ref.watch(uiPrefsProvider.select((p) => p.at(_path)));
  return [
    for (final e in asJson(v).entries)
      (
        id: e.key,
        name: jString(asJson(e.value), 'name'),
        subject: jString(asJson(e.value), 'subject'),
        text: jString(asJson(e.value), 'text'),
      ),
  ]..sort((a, b) => a.name.toLowerCase().compareTo(b.name.toLowerCase()));
});

Json _json(SavedText t) => {
  'name': t.name,
  if (t.subject.isNotEmpty) 'subject': t.subject,
  'text': t.text,
};

int _size(SavedText t) => utf8.encode(t.name + t.subject + t.text).length;

final _blank = RegExp(
  r'\{([\p{L}\p{N}][\p{L}\p{N} _\-]{0,39})\}',
  unicode: true,
);

/// What the app fills in by itself.
const _known = {'name', 'email', 'date'};

/// The blanks of [t] to ask for, such as `order number` for
/// `{order number}`.
List<String> blanksOf(SavedText t) => {
  for (final m in _blank.allMatches('${t.subject}\n${t.text}'))
    if (!_known.contains(m[1])) m[1]!,
}.toList();

String _fillBlanks(String s, Map<String, String> values) =>
    s.replaceAllMapped(_blank, (m) => values[m[1]] ?? m[0]!);

/// Asks for the blanks of [t]. Null when the user goes back.
Future<SavedText?> fillSavedText(BuildContext context, SavedText t) async {
  final blanks = blanksOf(t);
  if (blanks.isEmpty) return t;
  final values = await showDialog<Map<String, String>>(
    context: context,
    builder: (_) => _BlanksDialog(t.name, blanks),
  );
  return values == null
      ? null
      : (
          id: t.id,
          name: t.name,
          subject: _fillBlanks(t.subject, values),
          text: _fillBlanks(t.text, values),
        );
}

class _BlanksDialog extends StatefulWidget {
  const _BlanksDialog(this.title, this.blanks);
  final String title;
  final List<String> blanks;

  @override
  State<_BlanksDialog> createState() => _BlanksDialogState();
}

class _BlanksDialogState extends State<_BlanksDialog> {
  late final _fields = [for (final _ in widget.blanks) TextEditingController()];

  @override
  void dispose() {
    for (final c in _fields) {
      c.dispose();
    }
    super.dispose();
  }

  void _done() => Navigator.pop(context, {
    for (final (i, b) in widget.blanks.indexed) b: _fields[i].text.trim(),
  });

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    return AlertDialog(
      title: Text(widget.title),
      scrollable: true,
      content: SizedBox(
        width: 400,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          spacing: 12,
          children: [
            for (final (i, b) in widget.blanks.indexed)
              TextField(
                key: Key('blank.$b'),
                controller: _fields[i],
                autofocus: i == 0,
                textInputAction: i < widget.blanks.length - 1
                    ? TextInputAction.next
                    : TextInputAction.done,
                onSubmitted: i < widget.blanks.length - 1
                    ? null
                    : (_) => _done(),
                decoration: InputDecoration(labelText: b),
              ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('blank.done'),
          onPressed: _done,
          child: Text(l.insert),
        ),
      ],
    );
  }
}

/// The text the user picks, null for none.
Future<SavedText?> pickSavedText(BuildContext context) => showDialog<SavedText>(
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
                  onTap: () => Navigator.pop(context, t),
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
      body: PageColumn(
        maxWidth: 760,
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
  late final _subject = TextEditingController(text: widget.was?.subject);
  late final _text = TextEditingController(text: widget.was?.text);

  @override
  void dispose() {
    _name.dispose();
    _subject.dispose();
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
      subject: _subject.text.trim(),
      text: _text.text.trim(),
    );
    final others = ref.read(savedTextsProvider).where((o) => o.id != t.id);
    if (others.fold(_size(t), (n, o) => n + _size(o)) > _maxAll) {
      context.toasts.error(context.l10n.savedTextsFull);
      return;
    }
    // Null takes out what was there.
    _set(t.id, {'subject': null, ..._json(t)});
    Navigator.pop(context);
  }

  /// Can be taken back, so it does not ask.
  void _delete(SavedText was) {
    final l = context.l10n;
    final prefs = ref.read(uiPrefsProvider.notifier);
    _set(was.id, null);
    context.toasts.show(
      l.savedTextDeleted(was.name),
      action: ToastAction(l.undo, () => prefs.set(_path, {was.id: _json(was)})),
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
        body: PageColumn(
          maxWidth: 760,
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
                key: const Key('text.subject'),
                controller: _subject,
                maxLength: 200,
                textCapitalization: TextCapitalization.sentences,
                decoration: InputDecoration(
                  labelText: l.savedTextSubject,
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
                '${l.signatureHelp('{name}', '{email}', '{date}')} '
                '${l.savedTextBlanks('{${l.savedTextBlankExample}}')}',
                style: t.textTheme.bodySmall?.copyWith(
                  color: t.colorScheme.onSurfaceVariant,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
