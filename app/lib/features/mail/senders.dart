import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../live/live_events.dart';
import '../../core/widgets/page_column.dart';
import '../../core/widgets/loading.dart';

final sendersProvider = FutureProvider.autoDispose<List<SenderEntry>>((
  ref,
) async {
  ref.watch(liveEventsProvider.select((s) => s.revision));
  return ref.watch(apiProvider).senders();
});

/// The domain of an address, lowercase; null if it has none.
String? domainOf(String address) {
  final at = address.lastIndexOf('@');
  if (at < 0 || at == address.length - 1) return null;
  return address.substring(at + 1).trim().toLowerCase();
}

/// Asks whether to block just [address] or its whole domain, then blocks.
Future<void> blockSender(
  BuildContext context,
  WidgetRef ref,
  String address,
) async {
  final l = context.l10n;
  final addr = address.trim().toLowerCase();
  final domain = domainOf(addr);
  final pattern = await showDialog<String>(
    context: context,
    builder: (context) => _BlockDialog(address: addr, domain: domain),
  );
  if (pattern == null || !context.mounted) return;
  final toasts = context.toasts;
  try {
    final n = await ref.read(apiProvider).setSender(pattern, 'block');
    toasts.show(l.senderBlocked(n, pattern));
    ref.invalidate(sendersProvider);
  } on ApiException catch (e) {
    toasts.error(describeError(l, e));
  }
}

Future<void> allowSender(
  BuildContext context,
  WidgetRef ref,
  String address,
) async {
  final l = context.l10n;
  final toasts = context.toasts;
  final pattern = address.trim().toLowerCase();
  try {
    final n = await ref.read(apiProvider).setSender(pattern, 'allow');
    toasts.show(l.senderAllowed(n, pattern));
    ref.invalidate(sendersProvider);
  } on ApiException catch (e) {
    toasts.error(describeError(l, e));
  }
}

class _BlockDialog extends StatefulWidget {
  const _BlockDialog({required this.address, required this.domain});
  final String address;
  final String? domain;

  @override
  State<_BlockDialog> createState() => _BlockDialogState();
}

class _BlockDialogState extends State<_BlockDialog> {
  late String _choice = widget.address;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final domain = widget.domain;
    return AlertDialog(
      scrollable: true,
      title: Text(l.blockTitle),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(l.blockBody),
          const SizedBox(height: 8),
          RadioGroup<String>(
            groupValue: _choice,
            onChanged: (v) => setState(() => _choice = v ?? _choice),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                RadioListTile<String>(
                  key: const Key('block.address'),
                  contentPadding: EdgeInsets.zero,
                  value: widget.address,
                  title: Text(l.blockOnlyAddress(widget.address)),
                ),
                if (domain != null)
                  RadioListTile<String>(
                    key: const Key('block.domain'),
                    contentPadding: EdgeInsets.zero,
                    value: '@$domain',
                    title: Text(l.blockWholeDomain(domain)),
                  ),
              ],
            ),
          ),
        ],
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('block.confirm'),
          onPressed: () => Navigator.of(context).pop(_choice),
          child: Text(l.block),
        ),
      ],
    );
  }
}

/// Settings › Blocked and allowed senders.
class SendersScreen extends ConsumerWidget {
  const SendersScreen({super.key});

  Future<void> _add(BuildContext context, WidgetRef ref) async {
    final l = context.l10n;
    final r = await showDialog<(String, String)>(
      context: context,
      builder: (_) => const _AddSenderDialog(),
    );
    if (r == null || !context.mounted) return;
    final toasts = context.toasts;
    try {
      final n = await ref.read(apiProvider).setSender(r.$1, r.$2);
      toasts.show(
        r.$2 == 'block' ? l.senderBlocked(n, r.$1) : l.senderAllowed(n, r.$1),
      );
      ref.invalidate(sendersProvider);
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
  }

  Future<void> _remove(
    BuildContext context,
    WidgetRef ref,
    SenderEntry e,
  ) async {
    final l = context.l10n;
    final toasts = context.toasts;
    try {
      await ref.read(apiProvider).removeSender(e.pattern);
      ref.invalidate(sendersProvider);
    } on ApiException catch (err) {
      toasts.error(describeError(l, err));
    }
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final t = Theme.of(context);
    final async = ref.watch(sendersProvider);
    Widget section(String title, List<SenderEntry> list, IconData icon) =>
        Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 16, 16, 4),
              child: Text(title, style: t.textTheme.titleSmall),
            ),
            for (final e in list)
              ListTile(
                key: Key('senders.row.${e.pattern}'),
                leading: Icon(icon),
                title: Text(e.pattern),
                trailing: IconButton(
                  key: Key('senders.remove.${e.pattern}'),
                  tooltip: l.senderRemove(e.pattern),
                  icon: const Icon(Icons.close),
                  onPressed: () => _remove(context, ref, e),
                ),
              ),
          ],
        );

    return Scaffold(
      appBar: AppBar(title: Text(l.sendersTitle)),
      floatingActionButton: FloatingActionButton.extended(
        key: const Key('senders.add'),
        onPressed: () => _add(context, ref),
        icon: const Icon(Icons.add),
        label: Text(l.senderAdd),
      ),
      body: PageColumn(
        maxWidth: 640,
        child: async.when(
          skipLoadingOnReload: true,
          loading: () => const Loading(),
          error: (e, _) => Center(child: Text(describeError(l, e))),
          data: (all) {
            final blocked = all.where((e) => e.blocked).toList();
            final allowed = all.where((e) => !e.blocked).toList();
            return ListView(
              padding: const EdgeInsets.only(bottom: 96),
              children: [
                Padding(
                  padding: const EdgeInsets.fromLTRB(16, 16, 16, 0),
                  child: Text(
                    all.isEmpty ? l.sendersEmpty : l.sendersHint,
                    style: t.textTheme.bodyMedium,
                  ),
                ),
                if (blocked.isNotEmpty)
                  section(l.sendersBlocked, blocked, Icons.block),
                if (allowed.isNotEmpty)
                  section(
                    l.sendersAllowed,
                    allowed,
                    Icons.check_circle_outline,
                  ),
              ],
            );
          },
        ),
      ),
    );
  }
}

class _AddSenderDialog extends StatefulWidget {
  const _AddSenderDialog();

  @override
  State<_AddSenderDialog> createState() => _AddSenderDialogState();
}

class _AddSenderDialogState extends State<_AddSenderDialog> {
  final _form = GlobalKey<FormState>();
  final _pattern = TextEditingController();
  String _kind = 'block';

  static final _valid = RegExp(
    r'^([^\s@,;"<>]+)?@[a-z0-9-]+(\.[a-z0-9-]+)+$',
    caseSensitive: false,
  );

  @override
  void dispose() {
    _pattern.dispose();
    super.dispose();
  }

  void _submit() {
    if (!_form.currentState!.validate()) return;
    Navigator.of(context).pop((_pattern.text.trim().toLowerCase(), _kind));
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    return AlertDialog(
      scrollable: true,
      title: Text(l.senderAdd),
      content: Form(
        key: _form,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            TextFormField(
              key: const Key('senders.pattern'),
              controller: _pattern,
              autofocus: true,
              decoration: InputDecoration(labelText: l.senderPattern),
              validator: (v) =>
                  _valid.hasMatch(v?.trim() ?? '') ? null : l.senderInvalid,
              onFieldSubmitted: (_) => _submit(),
            ),
            const SizedBox(height: 16),
            SegmentedButton<String>(
              segments: [
                ButtonSegment(
                  value: 'block',
                  label: Text(l.block),
                  icon: const Icon(Icons.block),
                ),
                ButtonSegment(
                  value: 'allow',
                  label: Text(l.allow),
                  icon: const Icon(Icons.check_circle_outline),
                ),
              ],
              selected: {_kind},
              onSelectionChanged: (s) => setState(() => _kind = s.first),
            ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('senders.save'),
          onPressed: _submit,
          child: Text(l.save),
        ),
      ],
    );
  }
}
