import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_client.dart';
import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/assistants/assistant_link.dart';
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../mail/labels.dart';
import '../accounts/accounts_controller.dart';
import '../accounts/address_picker.dart';
import '../../core/widgets/page_column.dart';
import '../../core/widgets/loading.dart';
import '../theme/theme_settings.dart';

final agentsProvider = FutureProvider.autoDispose<List<Agent>>(
  (ref) => ref.watch(apiProvider).agents(),
);

/// Settings › AI assistants: who may use the mail over MCP.
class AgentsScreen extends ConsumerWidget {
  const AgentsScreen({super.key});

  Future<void> _add(BuildContext context, WidgetRef ref) async {
    final made = await showDialog<Object>(
      context: context,
      builder: (_) => const _AddAgentDialog(),
    );
    if (made is! NewAgent || !context.mounted) return;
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
      final known = [
        for (final id in ids) ?accounts[id]?.email,
        for (final x in a.addresses)
          if (accounts.containsKey(x.accountId)) x.address,
      ];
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
      body: PageColumn(
        maxWidth: 640,
        child: ref
            .watch(agentsProvider)
            .when(
              loading: () => const Loading(),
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
    );
  }
}

/// Asks about an assistant that sent the browser here, once signed in.
class AssistantRequestHost extends ConsumerStatefulWidget {
  const AssistantRequestHost({super.key, required this.child});
  final Widget child;

  @override
  ConsumerState<AssistantRequestHost> createState() =>
      _AssistantRequestHostState();
}

class _AssistantRequestHostState extends ConsumerState<AssistantRequestHost> {
  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => _ask());
  }

  Future<void> _ask() async {
    final link = ref.read(assistantLinkProvider);
    final id = link.pending;
    if (id == null || !mounted) return;
    final l = context.l10n;
    final toasts = context.toasts;
    final AgentRequest request;
    try {
      request = await ref.read(apiProvider).agentRequest(id);
    } on ApiException catch (e) {
      if (e.statusCode == 404) link.done();
      toasts.error(
        e.statusCode == 404 ? l.agentRequestGone : describeError(l, e),
      );
      return;
    }
    if (!mounted) return;
    final url = await showDialog<Object>(
      context: context,
      barrierDismissible: false,
      builder: (_) => PopScope(
        canPop: false,
        child: _AddAgentDialog(id: id, request: request),
      ),
    );
    link.done();
    if (url is String) link.leave(url);
  }

  @override
  Widget build(BuildContext context) => widget.child;
}

/// Name and limits. Pops the [NewAgent] the server made or, for a
/// [request], the address to go back to.
class _AddAgentDialog extends ConsumerStatefulWidget {
  const _AddAgentDialog({this.id, this.request});
  final String? id;
  final AgentRequest? request;

  @override
  ConsumerState<_AddAgentDialog> createState() => _AddAgentDialogState();
}

class _AddAgentDialogState extends ConsumerState<_AddAgentDialog> {
  late final _name = TextEditingController(text: widget.request?.name);
  bool _all = true;
  bool _limit = false;
  final _labels = <String>{};
  bool _canChange = false;
  Picked _picked = (accounts: const {}, addresses: const {});
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  bool _gone = false;

  Future<void> _run(Future<Object> Function(MailmuxApi) act) async {
    final l = context.l10n;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final done = await act(ref.read(apiProvider));
      if (mounted) Navigator.of(context).pop(done);
    } on ApiException catch (e) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _error = widget.id != null && e.statusCode == 404
            ? l.agentRequestGone
            : describeError(l, e);
      });
      // Nothing left to decide.
      if (widget.id != null && e.statusCode == 404) _gone = true;
    }
  }

  Future<Object> _create(MailmuxApi api) {
    final name = _name.text.trim();
    final accounts = _all ? null : _picked.accounts.toList();
    final addresses = _all
        ? const <GroupAddress>[]
        : _picked.addresses.toList();
    final labels = _limit ? _labels.toList() : null;
    final id = widget.id;
    return id == null
        ? api.createAgent(
            name,
            accounts,
            addresses: addresses,
            labelIds: labels,
            canChange: _canChange,
          )
        : api.approveAgent(
            id,
            name,
            accounts,
            addresses: addresses,
            labelIds: labels,
            canChange: _canChange,
          );
  }

  void _cancel() {
    final id = widget.id;
    if (id == null || _gone) return Navigator.of(context).pop();
    _run((api) => api.denyAgent(id));
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final request = widget.request;
    final labels = ref.watch(labelsProvider).value ?? const <MailLabel>[];
    final ready =
        !_busy &&
        !_gone &&
        _name.text.trim().isNotEmpty &&
        (_all || _picked.accounts.isNotEmpty || _picked.addresses.isNotEmpty) &&
        (!_limit || _labels.isNotEmpty);
    return AlertDialog(
      scrollable: true,
      title: Text(
        request == null ? l.agentAdd : l.agentRequestTitle(request.name),
      ),
      content: SizedBox(
        width: 420,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (request != null) ...[
              Text(switch (request.to) {
                final to? => l.agentRequestTo(to),
                null => l.agentRequestLocal,
              }, key: const Key('agents.request')),
              const SizedBox(height: 16),
            ],
            TextField(
              key: const Key('agents.name'),
              controller: _name,
              autofocus: request == null,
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
              AddressPicker(
                name: 'agents',
                single: ref.watch(singleAddressesProvider),
                picked: _picked,
                onChanged: (p) => setState(() => _picked = p),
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
          key: const Key('agents.cancel'),
          onPressed: _busy ? null : _cancel,
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('agents.save'),
          onPressed: ready ? () => _run(_create) : null,
          child: Text(request == null ? l.agentCreate : l.agentRequestAllow),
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
          style: CodeFont.of(context),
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
