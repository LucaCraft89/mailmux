import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../live/live_events.dart';
import 'after_action.dart';
import 'mail_controllers.dart';
import 'mail_view.dart';
import '../theme/theme_settings.dart';
import '../../core/widgets/page_column.dart';
import '../../core/widgets/loading.dart';

/// The user's Mailmux labels, by name. Refetched on live `changed` events;
/// empty on servers that predate them.
final labelsProvider = FutureProvider.autoDispose<List<MailLabel>>((ref) async {
  ref.watch(liveEventsProvider.select((s) => s.revision));
  try {
    return await ref.watch(apiProvider).labels();
  } on NotFoundException {
    return const [];
  }
});

final labelByIdProvider = Provider.autoDispose<Map<String, MailLabel>>(
  (ref) => {
    for (final l in ref.watch(labelsProvider).value ?? const <MailLabel>[])
      l.id: l,
  },
);

/// Colours a label can have, by stored name.
const labelPalette = <String, MaterialColor>{
  'red': Colors.red,
  'orange': Colors.orange,
  'amber': Colors.amber,
  'green': Colors.green,
  'teal': Colors.teal,
  'blue': Colors.blue,
  'indigo': Colors.indigo,
  'purple': Colors.purple,
  'pink': Colors.pink,
  'brown': Colors.brown,
};

/// A label's colour, readable on this theme's surfaces.
Color labelColor(ColorScheme cs, String? color) {
  final dark = cs.brightness == Brightness.dark;
  final m = color == null ? null : labelPalette[color];
  if (m != null) return dark ? m.shade300 : m.shade700;

  if (color != null && color.length == 7 && color.startsWith('#')) {
    final v = int.tryParse(color.substring(1), radix: 16);
    if (v != null) {
      final c = HSLColor.fromColor(Color(0xFF000000 | v));
      return c
          .withLightness(c.lightness.clamp(dark ? 0.7 : 0.0, dark ? 1.0 : 0.4))
          .toColor();
    }
  }
  return cs.secondary;
}

/// A small coloured chip with the label's name, for list rows.
class LabelChip extends StatelessWidget {
  const LabelChip({super.key, required this.label});
  final MailLabel label;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final c = labelColor(theme.colorScheme, label.color);
    return Container(
      key: Key('labelChip.${label.id}'),
      constraints: const BoxConstraints(maxWidth: 120),
      padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 1),
      decoration: BoxDecoration(
        color: c.withValues(alpha: 0.14),
        borderRadius: Corners.of(context, 6),
      ),
      child: Text(
        label.name,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: theme.textTheme.labelSmall?.copyWith(
          color: c,
          fontWeight: FontWeight.w600,
        ),
      ),
    );
  }
}

/// Chips for [ids], in label order, leaving out the one the list shows.
List<Widget> labelChips(WidgetRef ref, List<String> ids, MailView? view) {
  if (ids.isEmpty) return const [];
  final all = ref.watch(labelsProvider).value ?? const <MailLabel>[];
  return [
    for (final l in all)
      if (ids.contains(l.id) && l.id != view?.labelId)
        Padding(
          padding: const EdgeInsets.only(right: 4),
          child: LabelChip(label: l),
        ),
  ];
}

/// Asks which labels [threadIds] should have and applies the changes. The
/// labels they have now come from the list the user is looking at.
Future<void> pickLabels(
  BuildContext context,
  WidgetRef ref, {
  required List<String> threadIds,
  Map<String, List<String>>? current,
}) async {
  if (threadIds.isEmpty) return;
  final container = ProviderScope.containerOf(context, listen: false);
  final view = container.read(selectedViewProvider);
  final items = {
    for (final t in container.read(threadListProvider(view)).items) t.id: t,
  };
  final now =
      current ??
      {
        for (final id in threadIds)
          if (items[id] case final t?) id: t.labels,
      };
  final changes = await showDialog<Map<String, bool>>(
    context: context,
    builder: (_) => _LabelPicker(
      threadIds: threadIds,
      current: now,
      partial: threadIds.any((id) => !now.containsKey(id)),
    ),
  );
  if (changes == null || changes.isEmpty || !context.mounted) return;
  final l = context.l10n;
  final toasts = context.toasts;
  final api = container.read(apiProvider);
  final list = container.read(threadListProvider(view).notifier);
  try {
    for (final MapEntry(key: label, value: add) in changes.entries) {
      list.setLabelLocally(threadIds.toSet(), label, add: add);
      await api.applyLabel(threadIds, label, add: add);
      if (!add && view.labelId == label) list.removeLocally(threadIds.toSet());
    }
    container.read(threadSelectionProvider.notifier).clear();
    toasts.show(l.labelsUpdated, key: const Key('thread.action'));
  } on ApiException catch (e) {
    toasts.error(describeError(l, e));
    await list.refresh();
  }
}

/// Takes the label the list shows off [threadIds].
Future<void> removeViewLabel(
  BuildContext context,
  WidgetRef ref,
  List<String> threadIds,
) async {
  final container = ProviderScope.containerOf(context, listen: false);
  final view = container.read(selectedViewProvider);
  final label = view.labelId;
  if (label == null || threadIds.isEmpty) return;
  final l = context.l10n;
  final toasts = context.toasts;
  final list = container.read(threadListProvider(view).notifier);
  final ids = threadIds.toSet();
  container.read(threadSelectionProvider.notifier).clear();
  leaveThreads(container, ids);
  list.removeLocally(ids);
  try {
    await container.read(apiProvider).applyLabel(threadIds, label, add: false);
    toasts.show(
      l.labelRemoved(view.labelName ?? ''),
      key: const Key('thread.action'),
      action: ToastAction(l.undo, () async {
        await container
            .read(apiProvider)
            .applyLabel(threadIds, label, add: true);
        await list.refresh();
      }),
    );
  } on ApiException catch (e) {
    toasts.error(describeError(l, e));
    await list.refresh();
  }
}

class _LabelPicker extends ConsumerStatefulWidget {
  const _LabelPicker({
    required this.threadIds,
    required this.current,
    required this.partial,
  });
  final List<String> threadIds;

  /// Some are not in the list: what labels they have is not known.
  final bool partial;
  final Map<String, List<String>> current;

  @override
  ConsumerState<_LabelPicker> createState() => _LabelPickerState();
}

class _LabelPickerState extends ConsumerState<_LabelPicker> {
  /// Label id → wanted on (true) or off (false); absent: as it is.
  final _changes = <String, bool>{};
  final _filter = TextEditingController();
  bool _creating = false;

  @override
  void dispose() {
    _filter.dispose();
    super.dispose();
  }

  /// true: on every thread, false: on none, null: on some.
  bool? _state(String id) {
    if (_changes[id] case final v?) return v;
    if (widget.partial) return null;
    final on = widget.threadIds
        .where((t) => widget.current[t]?.contains(id) ?? false)
        .length;
    if (on == 0) return false;
    if (on == widget.threadIds.length) return true;
    return null;
  }

  Future<void> _create(String name) async {
    final l = context.l10n;
    final toasts = context.toasts;
    setState(() => _creating = true);
    try {
      final label = await ref.read(apiProvider).createLabel(name.trim());
      ref.invalidate(labelsProvider);
      _filter.clear();
      setState(() => _changes[label.id] = true);
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    } finally {
      if (mounted) setState(() => _creating = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final all = ref.watch(labelsProvider).value ?? const <MailLabel>[];
    final q = _filter.text.trim().toLowerCase();
    final shown = [
      for (final x in all)
        if (q.isEmpty || x.name.toLowerCase().contains(q)) x,
    ];
    final exact = all.any((x) => x.name.toLowerCase() == q);
    return AlertDialog(
      title: Text(l.labelsTitle),
      contentPadding: const EdgeInsets.fromLTRB(16, 16, 16, 0),
      content: SizedBox(
        width: 360,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            TextField(
              key: const Key('labels.filter'),
              controller: _filter,
              autofocus: true,
              decoration: InputDecoration(
                prefixIcon: const Icon(Icons.search),
                hintText: l.labelsFilterHint,
                isDense: true,
              ),
              onChanged: (_) => setState(() {}),
              onSubmitted: (v) {
                if (v.trim().isNotEmpty && !exact) _create(v);
              },
            ),
            const SizedBox(height: 8),
            Flexible(
              child: ListView(
                shrinkWrap: true,
                children: [
                  for (final x in shown)
                    CheckboxListTile(
                      key: Key('labels.pick.${x.id}'),
                      tristate: true,
                      value: _state(x.id),
                      controlAffinity: ListTileControlAffinity.leading,
                      contentPadding: EdgeInsets.zero,
                      secondary: Icon(
                        Icons.label,
                        color: labelColor(cs, x.color),
                      ),
                      title: Text(x.name, overflow: TextOverflow.ellipsis),
                      // Mixed → on → off → on ...
                      onChanged: (_) => setState(
                        () => _changes[x.id] = !(_state(x.id) ?? false),
                      ),
                    ),
                  if (q.isNotEmpty && !exact)
                    ListTile(
                      key: const Key('labels.create'),
                      contentPadding: EdgeInsets.zero,
                      enabled: !_creating,
                      leading: const Icon(Icons.new_label_outlined),
                      title: Text(l.labelCreateNamed(_filter.text.trim())),
                      onTap: () => _create(_filter.text),
                    ),
                  if (all.isEmpty && q.isEmpty)
                    Padding(
                      padding: const EdgeInsets.symmetric(vertical: 16),
                      child: Text(
                        l.labelsEmptyHint,
                        style: TextStyle(color: cs.onSurfaceVariant),
                      ),
                    ),
                ],
              ),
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
          key: const Key('labels.apply'),
          onPressed: () {
            // Only what really changes.
            final out = <String, bool>{};
            for (final MapEntry(key: id, value: on) in _changes.entries) {
              final had = widget.threadIds.where(
                (t) => widget.current[t]?.contains(id) ?? false,
              );
              if (on && had.length < widget.threadIds.length) out[id] = true;
              if (!on && (had.isNotEmpty || widget.partial)) out[id] = false;
            }
            Navigator.pop(context, out);
          },
          child: Text(l.apply),
        ),
      ],
    );
  }
}

/// Creates a label ([label] null) or renames, recolours or deletes one.
Future<void> editLabel(
  BuildContext context,
  WidgetRef ref, {
  MailLabel? label,
}) => showDialog<void>(
  context: context,
  builder: (_) => _LabelEditor(label: label),
);

class _LabelEditor extends ConsumerStatefulWidget {
  const _LabelEditor({this.label});
  final MailLabel? label;

  @override
  ConsumerState<_LabelEditor> createState() => _LabelEditorState();
}

class _LabelEditorState extends ConsumerState<_LabelEditor> {
  late final _name = TextEditingController(text: widget.label?.name ?? '');
  late String? _color = widget.label?.color;
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    final name = _name.text.trim();
    if (name.isEmpty) return;
    setState(() => _busy = true);
    final api = ref.read(apiProvider);
    try {
      final old = widget.label;
      if (old == null) {
        await api.createLabel(name, color: _color);
      } else {
        await api.updateLabel(
          old.id,
          name: name == old.name ? null : name,
          color: _color,
          clearColor: _color == null && old.color != null,
        );
      }
      ref.invalidate(labelsProvider);
      if (mounted) Navigator.pop(context);
    } on ApiException catch (e) {
      if (mounted) setState(() => _error = describeError(context.l10n, e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _delete() async {
    final l = context.l10n;
    final old = widget.label!;
    final ok = await showDialog<bool>(
      context: context,
      builder: (c) => AlertDialog(
        title: Text(l.labelDeleteTitle(old.name)),
        content: Text(l.labelDeleteBody),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(c, false),
            child: Text(l.cancel),
          ),
          FilledButton(
            key: const Key('label.delete.confirm'),
            onPressed: () => Navigator.pop(c, true),
            child: Text(l.delete),
          ),
        ],
      ),
    );
    if (ok != true || !mounted) return;
    setState(() => _busy = true);
    try {
      try {
        await ref.read(apiProvider).deleteLabel(old.id);
      } on ConflictException catch (e) {
        if (mounted) {
          setState(
            () => _error = e.message == 'used_in_rule'
                ? l.usedInRule
                : l.aiPrivateLabelUsed,
          );
        }
        return;
      }
      ref.invalidate(labelsProvider);
      final views = ref.read(selectedViewProvider.notifier);
      if (ref.read(selectedViewProvider).labelId == old.id) {
        views.selectFolder(Folder.inbox);
      }
      if (mounted) Navigator.pop(context);
    } on ApiException catch (e) {
      if (mounted) setState(() => _error = describeError(context.l10n, e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    Widget swatch(String? name) {
      final selected = _color == name;
      return Tooltip(
        message: name ?? l.labelColorDefault,
        child: InkResponse(
          key: Key('label.color.${name ?? 'none'}'),
          onTap: () => setState(() => _color = name),
          radius: 20,
          child: Container(
            width: 32,
            height: 32,
            decoration: BoxDecoration(
              color: labelColor(cs, name),
              shape: BoxShape.circle,
              border: Border.all(
                color: selected ? cs.onSurface : Colors.transparent,
                width: 2.5,
              ),
            ),
            child: selected
                ? Icon(Icons.check, size: 18, color: cs.surface)
                : null,
          ),
        ),
      );
    }

    return AlertDialog(
      scrollable: true,
      title: Text(widget.label == null ? l.labelNew : l.labelEdit),
      content: SizedBox(
        width: 360,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            TextField(
              key: const Key('label.name'),
              controller: _name,
              autofocus: true,
              maxLength: 100,
              decoration: InputDecoration(
                labelText: l.labelName,
                errorText: _error,
              ),
              onChanged: (_) => setState(() {}),
              onSubmitted: (_) => _save(),
            ),
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                swatch(null),
                for (final c in labelPalette.keys) swatch(c),
              ],
            ),
            const SizedBox(height: 16),
            Text(
              l.labelOverlayHint,
              style: Theme.of(context).textTheme.bodySmall
                  ?.copyWith(color: cs.onSurfaceVariant),
            ),
          ],
        ),
      ),
      actions: [
        if (widget.label != null)
          TextButton(
            key: const Key('label.delete'),
            onPressed: _busy ? null : _delete,
            style: TextButton.styleFrom(foregroundColor: cs.error),
            child: Text(l.delete),
          ),
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('label.save'),
          onPressed: _busy || _name.text.trim().isEmpty ? null : _save,
          child: Text(l.save),
        ),
      ],
    );
  }
}

/// Settings › Labels: every Mailmux label, to rename, recolour or delete.
class LabelsScreen extends ConsumerWidget {
  const LabelsScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final async = ref.watch(labelsProvider);
    return Scaffold(
      appBar: AppBar(title: Text(l.labelsManage)),
      floatingActionButton: FloatingActionButton.extended(
        key: const Key('labels.new'),
        onPressed: () => editLabel(context, ref),
        icon: const Icon(Icons.new_label_outlined),
        label: Text(l.labelNew),
      ),
      body: async.when(
        skipLoadingOnReload: true,
        loading: () => const Loading(),
        error: (e, _) => Center(child: Text(describeError(l, e))),
        data: (labels) => PageColumn(
          maxWidth: 760,
          child: ListView(
            padding: const EdgeInsets.fromLTRB(16, 16, 16, 96),
            children: [
              Text(
                l.labelOverlayHint,
                style: Theme.of(context).textTheme.bodyMedium
                    ?.copyWith(color: cs.onSurfaceVariant),
              ),
              const SizedBox(height: 16),
              if (labels.isEmpty)
                Padding(
                  padding: const EdgeInsets.all(24),
                  child: Center(child: Text(l.labelsEmptyHint)),
                )
              else
                Card.outlined(
                  clipBehavior: Clip.antiAlias,
                  child: Column(
                    children: [
                      for (final x in labels)
                        ListTile(
                          key: Key('labels.row.${x.id}'),
                          leading: Icon(
                            Icons.label,
                            color: labelColor(cs, x.color),
                          ),
                          title: Text(x.name),
                          trailing: const Icon(Icons.edit_outlined),
                          onTap: () => editLabel(context, ref, label: x),
                        ),
                    ],
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }
}
