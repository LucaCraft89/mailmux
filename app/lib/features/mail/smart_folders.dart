import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/prefs/ui_prefs.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';

/// A saved search, opened from the drawer like a folder. Kept in the synced
/// preferences under `searches`, by id so that two devices do not overwrite
/// each other's.
@immutable
class SmartFolder {
  const SmartFolder(this.id, this.name, this.query);
  final String id;
  final String name;
  final String query;
}

/// Sorted by name.
final smartFoldersProvider = Provider<List<SmartFolder>>((ref) {
  final raw = ref.watch(uiPrefsProvider.select((p) => p.at(['searches'])));
  if (raw is! Map) return const [];
  return [
    for (final e in raw.entries)
      if (e.value case {'name': final String name, 'query': final String query}
          when name.isNotEmpty && query.isNotEmpty)
        SmartFolder('${e.key}', name, query),
  ]..sort((a, b) {
    final c = a.name.toLowerCase().compareTo(b.name.toLowerCase());
    return c != 0 ? c : a.id.compareTo(b.id);
  });
});

/// The smart folder that searches for [query], if there is one.
SmartFolder? smartFolderFor(List<SmartFolder> all, String? query) =>
    query == null ? null : all.where((f) => f.query == query).firstOrNull;

/// Asks for a name and saves [query], or renames or removes [folder].
Future<void> editSmartFolder(
  BuildContext context,
  WidgetRef ref, {
  required String query,
  SmartFolder? folder,
}) async {
  final l = context.l10n;
  final toasts = context.toasts;
  final prefs = ref.read(uiPrefsProvider.notifier);
  final name = await showDialog<String>(
    context: context,
    builder: (_) => _SmartFolderDialog(query: query, folder: folder),
  );
  if (name == null) return;
  final id =
      folder?.id ?? DateTime.now().microsecondsSinceEpoch.toRadixString(36);
  if (name.isEmpty) {
    unawaited(prefs.set(['searches', id], null));
    toasts.show(l.smartFolderRemoved(folder?.name ?? ''));
    return;
  }
  unawaited(prefs.set(['searches', id], {'name': name, 'query': query}));
  if (folder == null) toasts.show(l.smartFolderSaved(name));
}

/// Pops the name, or an empty string to remove the folder.
class _SmartFolderDialog extends StatefulWidget {
  const _SmartFolderDialog({required this.query, this.folder});
  final String query;
  final SmartFolder? folder;

  @override
  State<_SmartFolderDialog> createState() => _SmartFolderDialogState();
}

class _SmartFolderDialogState extends State<_SmartFolderDialog> {
  late final _name = TextEditingController(
    text: widget.folder?.name ?? widget.query,
  );

  @override
  void initState() {
    super.initState();
    _name.selection = TextSelection(
      baseOffset: 0,
      extentOffset: _name.text.length,
    );
  }

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  void _save() {
    final name = _name.text.trim();
    if (name.isNotEmpty) Navigator.of(context).pop(name);
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    return AlertDialog(
      scrollable: true,
      title: Text(
        widget.folder == null ? l.smartFolderSave : l.smartFolderEdit,
      ),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          TextField(
            key: const Key('smart.name'),
            controller: _name,
            autofocus: true,
            maxLength: 60,
            decoration: InputDecoration(
              labelText: l.smartFolderName,
              border: const OutlineInputBorder(),
              counterText: '',
            ),
            onSubmitted: (_) => _save(),
          ),
          const SizedBox(height: 12),
          Text(widget.query, style: t.textTheme.bodySmall),
        ],
      ),
      actions: [
        if (widget.folder != null)
          TextButton(
            key: const Key('smart.remove'),
            onPressed: () => Navigator.of(context).pop(''),
            child: Text(l.smartFolderRemove),
          ),
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('smart.save'),
          onPressed: _save,
          child: Text(l.save),
        ),
      ],
    );
  }
}
