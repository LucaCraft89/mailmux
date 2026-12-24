import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../mail/labels.dart';
import '../accounts/accounts_controller.dart';

final agentsProvider = FutureProvider.autoDispose<List<Agent>>(
  (ref) => ref.watch(apiProvider).agents(),
);

/// Settings › AI assistants: who may use the mail over MCP.
class AgentsScreen extends ConsumerWidget {
  const AgentsScreen({super.key});

  Future<void> _add(BuildContext context, WidgetRef ref) async {
    final made = await showDialog<NewAgent>(
      context: context,
      builder: (_) => const _AddAgentDialog(),
    );
    if (made == null || !context.mounted) return;
    ref.invalidate(agentsProvider);
    await showDialog<void>(
      context: context,
      barrierDismissible: false,
      builder: (_) =>
          _KeyDialog(made: made, address: ref.read(apiProvider).mcpAddress),
    );
  }

  Future<void> _remove(BuildContext context, WidgetRef ref, Agent a) async {
    final l = context.l10n;
    final toasts = context.toasts;
    final api = ref.read(apiProvider);
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(l.agentRemoveTitle(a.name)),
        content: Text(l.agentRemoveBody),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(false),
            child: Text(l.cancel),
          ),
          FilledButton(
            key: const Key('agents.remove.confirm'),
            onPressed: () => Navigator.of(context).pop(true),
            child: Text(l.remove),
          ),
        ],
      ),
    );
    if (ok != true) return;
    try {
      await api.removeAgent(a.id);
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
    if (context.mounted) ref.invalidate(agentsProvider);
  }

  Future<void> _allow(
    BuildContext context,
    WidgetRef ref,
    Agent a,
    bool canChange,
  ) async {
    final l = context.l10n;
    final toasts = context.toasts;
    try {
      await ref.read(apiProvider).setAgentCanChange(a.id, canChange);
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
    if (context.mounted) ref.invalidate(agentsProvider);
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final accounts = ref.watch(accountByIdProvider);
    final labels = ref.watch(labelByIdProvider);
    final locale = Localizations.localeOf(context).toString();
    String reads(Agent a) {
      final ids = a.accountIds;
      if (ids == null) return l.agentAllAccounts;
      final known = [for (final id in ids) ?accounts[id]?.email];
      return known.isEmpty ? l.agentNoAccounts : known.join(', ');
    }

    String limit(Agent a) {
      final ids = a.labelIds;
      if (ids == null) return '';
      final known = [for (final id in ids) ?labels[id]?.name];
      return '\n${known.isEmpty ? l.agentNoLabels : l.agentOnlyLabels(known.join(', '))}';
    }

    return Scaffold(
      appBar: AppBar(title: Text(l.agentsTitle)),
      floatingActionButton: FloatingActionButton.extended(
        key: const Key('agents.add'),
        onPressed: () => _add(context, ref),
        icon: const Icon(Icons.add),
        label: Text(l.agentAdd),
      ),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 640),
          child: ref
              .watch(agentsProvider)
              .when(
                loading: () => const Center(child: CircularProgressIndicator()),
                error: (e, _) => Center(child: Text(describeError(l, e))),
                data: (list) => ListView(
                  padding: const EdgeInsets.only(bottom: 96),
                  children: [
                    Padding(
                      padding: const EdgeInsets.all(16),
                      child: Text(l.agentsIntro),
                    ),
                    for (final a in list) ...[
                      ListTile(
                        key: Key('agents.row.${a.id}'),
                        leading: const Icon(Icons.smart_toy_outlined),
                        title: Text(a.name),
                        subtitle: Text(
                          '${reads(a)}${limit(a)}\n${a.lastUsed == null ? l.agentNeverUsed : l.agentLastUsed(formatFullDate(a.lastUsed, locale: locale))}',
                        ),
                        isThreeLine: true,
                        trailing: IconButton(
                          key: Key('agents.remove.${a.id}'),
                          tooltip: l.remove,
                          icon: const Icon(Icons.close),
                          onPressed: () => _remove(context, ref, a),
                        ),
                      ),
                      SwitchListTile(
                        key: Key('agents.change.${a.id}'),
                        contentPadding: const EdgeInsets.only(
                          left: 56,
                          right: 16,
                        ),
                        title: Text(l.agentCanChange),
                        value: a.canChange,
                        onChanged: (v) => _allow(context, ref, a, v),
                      ),
                    ],
                  ],
                ),
              ),
        ),
      ),
    );
  }
}

/// Name and accounts; pops what the server made.
class _AddAgentDialog extends ConsumerStatefulWidget {
  const _AddAgentDialog();

  @override
  ConsumerState<_AddAgentDialog> createState() => _AddAgentDialogState();
}

class _AddAgentDialogState extends ConsumerState<_AddAgentDialog> {
  final _name = TextEditingController();
  bool _all = true;
  bool _limit = false;
  final _labels = <String>{};
  bool _canChange = false;
  final _picked = <String>{};
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    final l = context.l10n;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final made = await ref
          .read(apiProvider)
          .createAgent(
            _name.text.trim(),
            _all ? null : _picked.toList(),
            labelIds: _limit ? _labels.toList() : null,
            canChange: _canChange,
          );
      if (mounted) Navigator.of(context).pop(made);
    } on ApiException catch (e) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _error = describeError(l, e);
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final accounts = ref.watch(accountsProvider).value ?? const <Account>[];
    final labels = ref.watch(labelsProvider).value ?? const <MailLabel>[];
    final ready =
        !_busy &&
        _name.text.trim().isNotEmpty &&
        (_all || _picked.isNotEmpty) &&
        (!_limit || _labels.isNotEmpty);
    return AlertDialog(
      scrollable: true,
      title: Text(l.agentAdd),
      content: SizedBox(
        width: 420,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            TextField(
              key: const Key('agents.name'),
              controller: _name,
              autofocus: true,
              maxLength: 60,
              onChanged: (_) => setState(() {}),
              decoration: InputDecoration(
                labelText: l.agentName,
                hintText: 'Claude',
                border: const OutlineInputBorder(),
                counterText: '',
              ),
            ),
            const SizedBox(height: 8),
            SwitchListTile(
              key: const Key('agents.all'),
              contentPadding: EdgeInsets.zero,
              title: Text(l.agentAllAccounts),
              value: _all,
              onChanged: (v) => setState(() => _all = v),
            ),
            if (!_all)
              for (final a in accounts)
                CheckboxListTile(
                  key: Key('agents.account.${a.id}'),
                  contentPadding: EdgeInsets.zero,
                  title: Text(a.email, overflow: TextOverflow.ellipsis),
                  value: _picked.contains(a.id),
                  onChanged: (v) => setState(
                    () => v == true ? _picked.add(a.id) : _picked.remove(a.id),
                  ),
                ),
            if (labels.isNotEmpty)
              SwitchListTile(
                key: const Key('agents.limit'),
                contentPadding: EdgeInsets.zero,
                title: Text(l.agentLimit),
                subtitle: Text(l.agentLimitHint),
                value: _limit,
                onChanged: (v) => setState(() => _limit = v),
              ),
            if (_limit)
              for (final a in labels)
                CheckboxListTile(
                  key: Key('agents.label.${a.id}'),
                  contentPadding: EdgeInsets.zero,
                  title: Text(a.name, overflow: TextOverflow.ellipsis),
                  value: _labels.contains(a.id),
                  onChanged: (v) => setState(
                    () => v == true ? _labels.add(a.id) : _labels.remove(a.id),
                  ),
                ),
            SwitchListTile(
              key: const Key('agents.canChange'),
              contentPadding: EdgeInsets.zero,
              title: Text(l.agentCanChange),
              subtitle: Text(l.agentCanChangeHint),
              value: _canChange,
              onChanged: (v) => setState(() => _canChange = v),
            ),
            const SizedBox(height: 8),
            Text(l.agentWarning, style: t.textTheme.bodySmall),
            if (_error != null)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Text(
                  _error!,
                  style: TextStyle(color: t.colorScheme.error),
                ),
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
          key: const Key('agents.save'),
          onPressed: ready ? _save : null,
          child: Text(l.agentCreate),
        ),
      ],
    );
  }
}

/// The key, shown this once, and how to use it.
class _KeyDialog extends StatelessWidget {
  const _KeyDialog({required this.made, required this.address});
  final NewAgent made;
  final String address;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    Widget value(String id, String title, String text) => Card.filled(
      child: ListTile(
        title: Text(title),
        subtitle: SelectableText(
          text,
          key: Key('agents.$id'),
          style: const TextStyle(fontFamily: 'monospace'),
        ),
        trailing: IconButton(
          tooltip: l.copy,
          icon: const Icon(Icons.copy),
          onPressed: () => Clipboard.setData(ClipboardData(text: text)),
        ),
      ),
    );
    return AlertDialog(
      scrollable: true,
      title: Text(l.agentKeyTitle(made.agent.name)),
      content: SizedBox(
        width: 480,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(l.agentKeyBody),
            const SizedBox(height: 8),
            value('address', l.agentAddress, address),
            value('key', l.agentKey, made.key),
            Text(l.agentClaudeAi, style: Theme.of(context).textTheme.bodySmall),
            value(
              'command',
              'Claude Code',
              'claude mcp add --transport http mailmux $address '
                  '--header "Authorization: Bearer ${made.key}"',
            ),
          ],
        ),
      ),
      actions: [
        FilledButton(
          key: const Key('agents.done'),
          onPressed: () => Navigator.of(context).pop(),
          child: Text(l.agentKeySaved),
        ),
      ],
    );
  }
}
