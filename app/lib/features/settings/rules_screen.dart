import 'dart:async';
import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../core/widgets/named_control.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../accounts/address_marks.dart';
import '../auth/session_controller.dart';
import '../compose/body_editor.dart' show filePickerProvider;
import '../mail/mail_controllers.dart';
import '../mail/inbox_tabs.dart';
import '../mail/labels.dart';
import '../mail/tabs.dart';
import '../../core/widgets/page_column.dart';
import '../../core/widgets/loading.dart';
import 'quiet_accounts.dart';
import 'rule_form.dart';

final rulesProvider = FutureProvider.autoDispose<List<MailRule>>(
  (ref) => ref.watch(apiProvider).rules(),
);

/// Folders and labels a rule can put mail in.
bool _ruleTarget(Mailbox m) => m.selectable && m.role == 'custom';

/// "Archive · Mark as read · Label: Work".
String describeActions(
  AppLocalizations l,
  List<RuleAction> actions,
  Map<String, Mailbox> boxes, [
  Map<String, MailLabel> labels = const {},
  List<MailTab> tabs = const [],
]) => actions
    .map(
      (a) => switch (a.type) {
        'archive' => l.ruleActionArchive,
        'mark_read' => l.ruleActionMarkRead,
        'star' => l.ruleActionStar,
        'trash' => l.ruleActionTrash,
        'spam' => l.ruleActionSpam,
        'notify' => l.ruleActionNotify,
        'silent' => l.ruleActionSilent,
        'webhook' => l.ruleActionWebhookNamed(
          Uri.tryParse(a.url ?? '')?.host ?? '?',
        ),
        'label' => l.ruleActionLabelNamed(boxes[a.mailboxId]?.name ?? '?'),
        'add_label' => l.ruleActionMailmuxLabelNamed(
          labels[a.labelId]?.name ?? '?',
        ),
        'tab' => l.ruleActionTabNamed(tabName(l, a.tab ?? '', tabs)),
        'later' when a.then == 'trash' => l.ruleLaterTrash(a.days ?? 0),
        'later' => l.ruleLaterArchive(a.days ?? 0),
        _ => a.type,
      },
    )
    .join(' · ');

String webhookError(AppLocalizations l, String error) => switch (error) {
  'blocked' => l.webhookBlocked,
  'unreachable' => l.webhookUnreachable,
  'full' => l.webhookFull,
  _ => l.webhookStatus(error),
};

/// Settings › Rules: what happens to new mail as it arrives.
class RulesScreen extends ConsumerWidget {
  const RulesScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final async = ref.watch(rulesProvider);
    final boxes = {
      for (final m in ref.watch(mailboxesProvider).value ?? const <Mailbox>[])
        m.id: m,
    };
    final accounts = ref.watch(accountByIdProvider);
    final labels = ref.watch(labelByIdProvider);
    final tabs = ref.watch(ownTabsProvider);
    return Scaffold(
      appBar: AppBar(
        title: Text(l.rules),
        actions: [
          IconButton(
            key: const Key('rules.import'),
            tooltip: l.rulesImport,
            icon: const Icon(Icons.upload_file),
            onPressed: () => importFilters(context, ref),
          ),
        ],
      ),
      floatingActionButton: FloatingActionButton.extended(
        key: const Key('rules.add'),
        onPressed: () => editRule(context, ref),
        icon: const Icon(Icons.add),
        label: Text(l.ruleNew),
      ),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 720),
          child: async.when(
            loading: () => const Loading(),
            error: (e, _) => Center(child: Text(describeError(l, e))),
            data: (rules) => _RuleList(
              rules: rules,
              onReorder: (ids) => _reorder(context, ref, ids),
              header: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Text(
                    l.rulesIntro,
                    style: Theme.of(context).textTheme.bodyMedium,
                  ),
                  const SizedBox(height: 16),
                  if (rules.isEmpty)
                    Padding(
                      padding: const EdgeInsets.symmetric(vertical: 48),
                      child: Text(l.rulesEmpty, textAlign: TextAlign.center),
                    ),
                ],
              ),
              itemBuilder: (r, i, count, move) => Card.outlined(
                key: Key('rule.${r.id}'),
                clipBehavior: Clip.antiAlias,
                child: ListTile(
                  onTap: () => editRule(context, ref, rule: r),
                  contentPadding: const EdgeInsetsDirectional.only(
                    start: 4,
                    end: 8,
                  ),
                  leading: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      if (count > 1)
                        ReorderableDragStartListener(
                          index: i,
                          child: MouseRegion(
                            cursor: SystemMouseCursors.grab,
                            child: Padding(
                              padding: const EdgeInsets.all(8),
                              child: Icon(
                                Icons.drag_indicator,
                                key: Key('rule.${r.id}.drag'),
                                semanticLabel: l.ruleDrag,
                              ),
                            ),
                          ),
                        )
                      else
                        const SizedBox(width: 12),
                      NamedControl(
                        name: r.name,
                        child: Switch(
                          key: Key('rule.${r.id}.enabled'),
                          value: r.enabled,
                          onChanged: (v) => _toggle(context, ref, r, v),
                        ),
                      ),
                    ],
                  ),
                  title: Text(r.name),
                  subtitle: Text.rich(
                    TextSpan(
                      text: [
                        describeQuery(l, r.query),
                        describeActions(l, r.actions, boxes, labels, tabs),
                        if (r.accountId case final id?)
                          r.address ?? accounts[id]?.label ?? '',
                        if (r.hits > 0) l.ruleHits(r.hits),
                      ].join('\n'),
                      children: [
                        if (r.webhookError case final e?)
                          TextSpan(
                            text: '\n${webhookError(l, e)}',
                            style: TextStyle(
                              color: Theme.of(context).colorScheme.error,
                            ),
                          ),
                      ],
                    ),
                  ),
                  isThreeLine: true,
                  trailing: PopupMenuButton<String>(
                    key: Key('rule.${r.id}.menu'),
                    onSelected: (v) => switch (v) {
                      'apply' => _apply(context, ref, r),
                      'up' => move(i, i - 1),
                      'down' => move(i, i + 1),
                      _ => _delete(context, ref, r),
                    },
                    itemBuilder: (_) => [
                      PopupMenuItem(
                        value: 'apply',
                        child: Text(l.ruleApplyNow),
                      ),
                      if (i > 0)
                        PopupMenuItem(value: 'up', child: Text(l.ruleMoveUp)),
                      if (i < count - 1)
                        PopupMenuItem(
                          value: 'down',
                          child: Text(l.ruleMoveDown),
                        ),
                      PopupMenuItem(value: 'delete', child: Text(l.delete)),
                    ],
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Future<void> _reorder(
    BuildContext context,
    WidgetRef ref,
    List<String> ids,
  ) async {
    final l = context.l10n;
    final toasts = context.toasts;
    try {
      await ref.read(apiProvider).reorderRules(ids);
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
    ref.invalidate(rulesProvider);
  }

  Future<void> _toggle(
    BuildContext context,
    WidgetRef ref,
    MailRule r,
    bool enabled,
  ) async {
    final l = context.l10n;
    final toasts = context.toasts;
    try {
      await ref.read(apiProvider).updateRule(r.id, r.toInput(enabled: enabled));
      ref.invalidate(rulesProvider);
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
  }

  Future<void> _apply(BuildContext context, WidgetRef ref, MailRule r) async {
    final l = context.l10n;
    final toasts = context.toasts;
    try {
      final n = await ref.read(apiProvider).applyRule(r.id);
      ref.invalidate(rulesProvider);
      toasts.show(l.ruleApplied(n));
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
  }

  Future<void> _delete(BuildContext context, WidgetRef ref, MailRule r) async {
    final l = context.l10n;
    final toasts = context.toasts;
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(l.ruleDeleteTitle(r.name)),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(l.cancel),
          ),
          FilledButton(
            key: const Key('rule.delete.confirm'),
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(l.delete),
          ),
        ],
      ),
    );
    if (ok != true) return;
    try {
      await ref.read(apiProvider).deleteRule(r.id);
      ref.invalidate(rulesProvider);
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
  }
}

/// The rules in the order they run. Reordering shows at once and is saved
/// in the background; the list from the server then takes over again.
class _RuleList extends StatefulWidget {
  const _RuleList({
    required this.rules,
    required this.header,
    required this.itemBuilder,
    required this.onReorder,
  });

  final List<MailRule> rules;
  final Widget header;
  final Widget Function(
    MailRule rule,
    int index,
    int count,
    void Function(int from, int to) move,
  )
  itemBuilder;
  final void Function(List<String> ids) onReorder;

  @override
  State<_RuleList> createState() => _RuleListState();
}

class _RuleListState extends State<_RuleList> {
  late List<MailRule> _rules = widget.rules;

  @override
  void didUpdateWidget(_RuleList old) {
    super.didUpdateWidget(old);
    if (!identical(old.rules, widget.rules)) _rules = widget.rules;
  }

  /// Moves the rule at [from] so that it ends up at index [to].
  void _move(int from, int to) {
    if (to < 0 || to >= _rules.length || from == to) return;
    final next = [..._rules];
    next.insert(to, next.removeAt(from));
    setState(() => _rules = next);
    widget.onReorder([for (final r in next) r.id]);
  }

  @override
  Widget build(BuildContext context) => ReorderableListView.builder(
    key: const Key('rules.list'),
    padding: const EdgeInsets.fromLTRB(16, 16, 16, 96),
    buildDefaultDragHandles: false,
    header: widget.header,
    itemCount: _rules.length,
    onReorderItem: _move,
    itemBuilder: (_, i) =>
        widget.itemBuilder(_rules[i], i, _rules.length, _move),
  );
}

/// Settings › Rules › Import: asks where the filters come from and which
/// account their labels or folders are in, picks the file and shows what
/// came across.
Future<void> importFilters(BuildContext context, WidgetRef ref) async {
  final l = context.l10n;
  final toasts = context.toasts;
  final accounts = ref.read(accountsProvider).value ?? const <Account>[];
  String? firstOf(Set<String> providers) => accounts
      .where((a) => providers.contains(a.provider))
      .map((a) => a.id)
      .firstOrNull;
  var format = 'gmail';
  String? account = firstOf({'gmail'});
  final go = await showDialog<bool>(
    context: context,
    builder: (ctx) => StatefulBuilder(
      builder: (ctx, setState) => AlertDialog(
        scrollable: true,
        title: Text(l.rulesImport),
        content: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 480),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              SegmentedButton<String>(
                key: const Key('rules.import.format'),
                segments: const [
                  ButtonSegment(value: 'gmail', label: Text('Gmail')),
                  ButtonSegment(
                    value: 'thunderbird',
                    label: Text('Thunderbird'),
                  ),
                ],
                selected: {format},
                showSelectedIcon: false,
                onSelectionChanged: (v) => setState(() {
                  format = v.first;
                  account = format == 'gmail'
                      ? firstOf({'gmail'})
                      : firstOf({'imap', 'pop3', 'jmap', 'ews'});
                }),
              ),
              const SizedBox(height: 16),
              Text(
                format == 'gmail'
                    ? l.rulesImportIntro
                    : l.rulesImportIntroThunderbird,
              ),
              const SizedBox(height: 16),
              DropdownButtonFormField<String?>(
                key: Key('rules.import.account.$format'),
                initialValue: account,
                decoration: InputDecoration(labelText: l.rulesImportAccount),
                items: [
                  DropdownMenuItem(value: null, child: Text(l.allAccounts)),
                  for (final a in accounts)
                    DropdownMenuItem(value: a.id, child: Text(a.label)),
                ],
                onChanged: (v) => setState(() => account = v),
              ),
            ],
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(l.cancel),
          ),
          FilledButton.icon(
            key: const Key('rules.import.pick'),
            onPressed: () => Navigator.pop(ctx, true),
            icon: const Icon(Icons.folder_open),
            label: Text(l.rulesImportPick),
          ),
        ],
      ),
    ),
  );
  if (go != true) return;
  final files = await ref.read(filePickerProvider)(images: false);
  if (files.isEmpty) return;
  final String xml;
  try {
    xml = utf8.decode(files.first.bytes);
  } on FormatException {
    toasts.error(l.rulesImportNotXml);
    return;
  }
  final looksRight = format == 'gmail'
      ? xml.contains('<feed')
      : xml.trimLeft().startsWith('version=');
  if (!looksRight) {
    toasts.error(l.rulesImportNotXml);
    return;
  }
  final RuleImportResult res;
  try {
    res = await ref
        .read(apiProvider)
        .importFilters(format, xml, accountId: account);
  } on ApiException catch (e) {
    toasts.error(describeError(l, e));
    return;
  }
  ref.invalidate(rulesProvider);
  if (!context.mounted) return;
  if (res.skipped.isEmpty && res.dropped.isEmpty) {
    toasts.show(l.rulesImported(res.created.length));
    return;
  }
  final t = Theme.of(context);
  await showDialog<void>(
    context: context,
    builder: (ctx) => AlertDialog(
      key: const Key('rules.import.result'),
      title: Text(l.rulesImported(res.created.length)),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (res.skipped.isNotEmpty) ...[
              Text(l.rulesImportSkipped, style: t.textTheme.titleSmall),
              for (final s in res.skipped)
                Padding(
                  padding: const EdgeInsets.only(top: 4),
                  child: Text(
                    '${s.query.isEmpty ? '—' : s.query}: ${s.reason}',
                  ),
                ),
              const SizedBox(height: 12),
            ],
            if (res.dropped.isNotEmpty) ...[
              Text(l.rulesImportDropped, style: t.textTheme.titleSmall),
              for (final d in res.dropped)
                Padding(padding: const EdgeInsets.only(top: 4), child: Text(d)),
            ],
          ],
        ),
      ),
      actions: [
        FilledButton(onPressed: () => Navigator.pop(ctx), child: Text(l.close)),
      ],
    ),
  );
}

/// Opens the rule editor; [query] prefills a new rule's search.
Future<void> editRule(
  BuildContext context,
  WidgetRef ref, {
  MailRule? rule,
  String? query,
  String? accountId,
  RuleForm? form,
  List<RuleAction> actions = const [],
}) => Navigator.of(context).push(
  MaterialPageRoute<void>(
    fullscreenDialog: true,
    builder: (_) => RuleEditor(
      rule: rule,
      initialQuery: form?.query ?? query,
      initialForm: form,
      initialAccount: accountId,
      initialActions: actions,
    ),
  ),
);

class RuleEditor extends ConsumerStatefulWidget {
  const RuleEditor({
    super.key,
    this.rule,
    this.initialQuery,
    this.initialAccount,
    this.initialForm,
    this.initialActions = const [],
  });

  /// [initialQuery] with lines that are still to fill in.
  final RuleForm? initialForm;
  final List<RuleAction> initialActions;
  final MailRule? rule;
  final String? initialQuery;
  final String? initialAccount;

  @override
  ConsumerState<RuleEditor> createState() => _RuleEditorState();
}

class _RuleEditorState extends ConsumerState<RuleEditor> {
  final _form = GlobalKey<FormState>();
  late final _name = TextEditingController(text: widget.rule?.name ?? '');
  late final _query = TextEditingController(
    text: widget.rule?.query ?? widget.initialQuery ?? '',
  );
  late String? _account = widget.rule?.accountId ?? widget.initialAccount;
  late String? _address = widget.rule?.address;

  /// The conditions; null while the search is written by hand. The text in
  /// [_query] is what counts, and only an edit here changes it.
  late RuleForm? _conditions = widget.initialForm ?? _formOf(_query.text);

  /// For the fields of the conditions, which come and go.
  late List<TextEditingController> _texts = _controllers();

  static RuleForm? _formOf(String query) {
    final f = RuleForm.parse(query);
    return f != null && f.conditions.isEmpty
        ? const RuleForm([RuleCondition(RuleField.from, RuleOp.contains)])
        : f;
  }

  List<TextEditingController> _controllers() => [
    for (final c in _conditions?.conditions ?? const <RuleCondition>[])
      TextEditingController(text: c.text),
  ];

  void _setForm(List<RuleCondition> conditions, {bool? any}) {
    final f = RuleForm(conditions, any: any ?? _conditions!.any);
    setState(() => _conditions = f);
    _query.text = f.query;
  }

  void _setCondition(int i, RuleCondition c) => _setForm([
    for (final (n, x) in _conditions!.conditions.indexed) n == i ? c : x,
  ]);

  void _addCondition() {
    _texts.add(TextEditingController());
    _setForm([
      ..._conditions!.conditions,
      const RuleCondition(RuleField.subject, RuleOp.contains),
    ]);
  }

  void _removeCondition(int i) {
    final gone = _texts.removeAt(i);
    _setForm([..._conditions!.conditions]..removeAt(i));
    WidgetsBinding.instance.addPostFrameCallback((_) => gone.dispose());
  }

  /// Between the form and the search as text.
  void _switchForm() {
    final old = _texts;
    setState(() {
      _conditions = _conditions == null ? _formOf(_query.text) : null;
      _texts = _controllers();
    });
    WidgetsBinding.instance.addPostFrameCallback((_) {
      for (final c in old) {
        c.dispose();
      }
    });
  }

  late final Set<String> _flags = {
    for (final a in widget.rule?.actions ?? widget.initialActions)
      if (!const {'label', 'add_label', 'tab', 'later'}.contains(a.type))
        a.type,
  };
  late final _later = widget.rule?.actions
      .where((a) => a.type == 'later')
      .firstOrNull;
  late String? _then = _later?.then;
  late final _days = TextEditingController(text: '${_later?.days ?? 30}');
  late String? _mmLabel = widget.rule?.actions
      .where((a) => a.type == 'add_label')
      .firstOrNull
      ?.labelId;
  late String? _tab = widget.rule?.actions
      .where((a) => a.type == 'tab')
      .firstOrNull
      ?.tab;
  late String? _label = widget.rule?.actions
      .where((a) => a.type == 'label')
      .firstOrNull
      ?.mailboxId;
  late final _hook = TextEditingController(
    text: widget.rule?.actions
        .where((a) => a.type == 'webhook')
        .firstOrNull
        ?.url,
  );
  bool _testing = false;
  bool _applyExisting = false;
  bool _busy = false;

  /// Search preview of the query: conversations it matches today.
  List<ThreadSummary>? _preview;
  bool _previewMore = false;
  Timer? _debounce;

  @override
  void initState() {
    super.initState();
    _query.addListener(_schedulePreview);
    if (_query.text.isNotEmpty) _schedulePreview();
  }

  @override
  void dispose() {
    _debounce?.cancel();
    _name.dispose();
    _query.dispose();
    for (final c in _texts) {
      c.dispose();
    }
    _hook.dispose();
    _days.dispose();
    super.dispose();
  }

  void _schedulePreview() {
    _debounce?.cancel();
    _debounce = Timer(const Duration(milliseconds: 400), _runPreview);
  }

  Future<void> _runPreview() async {
    final q = _query.text.trim();
    if (q.isEmpty) {
      if (mounted) setState(() => _preview = null);
      return;
    }
    try {
      final r = await ref
          .read(apiProvider)
          .search(q, limit: 6, account: _account, address: _address);
      if (!mounted || q != _query.text.trim()) return;
      setState(() {
        _previewMore = r.threads.length > 5;
        _preview = r.threads.take(5).toList();
      });
    } on ApiException {
      if (mounted) setState(() => _preview = null);
    }
  }

  List<RuleAction> get _actions => [
    // Labels first: archiving from the inbox should not lose the mail.
    if (_label case final id?) RuleAction.label(id),
    if (_mmLabel case final id?) RuleAction.addLabel(id),
    // One deleted since goes from the rule.
    if (_tab case final t?
        when inboxCategories.contains(t) ||
            ref.read(tabsProvider).value == null ||
            ref.read(ownTabsProvider).any((x) => x.id == t))
      RuleAction.toTab(t),
    for (final t in const [
      'mark_read',
      'star',
      'archive',
      'trash',
      'spam',
      'notify',
      'silent',
    ])
      if (_flags.contains(t)) RuleAction(t),
    if (_then case final t?) RuleAction.later(t, int.parse(_days.text.trim())),
    if (_flags.contains('webhook')) RuleAction.webhook(_hook.text.trim()),
  ];

  Future<void> _testHook() async {
    final l = context.l10n;
    final toasts = context.toasts;
    setState(() => _testing = true);
    try {
      final e = await ref.read(apiProvider).testWebhook(_hook.text.trim());
      e == null
          ? toasts.show(l.webhookTestOk)
          : toasts.error(webhookError(l, e));
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
    if (mounted) setState(() => _testing = false);
  }

  Future<void> _save() async {
    final l = context.l10n;
    if (!_form.currentState!.validate()) return;
    final query = _query.text.trim();
    final beta8 = ref.read(tabsProvider).value?.quiet != null;
    if (query.isEmpty && (_account == null || !beta8)) {
      context.toasts.error(l.ruleNeedsCondition, key: const Key('rule.error'));
      return;
    }
    if (_actions.isEmpty) {
      context.toasts.error(l.ruleNeedsAction, key: const Key('rule.error'));
      return;
    }
    setState(() => _busy = true);
    final api = ref.read(apiProvider);
    final toasts = context.toasts;
    final input = MailRule.input(
      name: _name.text.trim().isEmpty
          ? describeQuery(l, query).characters.take(100).toString()
          : _name.text.trim(),
      enabled: widget.rule?.enabled ?? true,
      query: query,
      accountId: _account,
      address: _address,
      actions: _actions,
    );
    try {
      final saved = widget.rule == null
          ? await api.createRule(input)
          : await api.updateRule(widget.rule!.id, input);
      if (_applyExisting) {
        final n = await api.applyRule(saved.id);
        toasts.show(l.ruleApplied(n));
      } else {
        toasts.show(l.ruleSaved);
      }
      ref.invalidate(rulesProvider);
      if (mounted) Navigator.of(context).pop();
    } on ApiException catch (e) {
      toasts.error(describeError(l, e), key: const Key('rule.error'));
      if (mounted) setState(() => _busy = false);
    }
  }

  /// What happens some days after the mail came.
  Widget _laterField(AppLocalizations l) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 12,
        children: [
          Expanded(
            child: DropdownButtonFormField<String?>(
              key: const Key('rule.later'),
              initialValue: _then,
              isExpanded: true,
              decoration: InputDecoration(
                labelText: l.ruleLater,
                prefixIcon: const Icon(Icons.auto_delete_outlined),
              ),
              items: [
                DropdownMenuItem(child: Text(l.ruleLaterKeep)),
                DropdownMenuItem(
                  value: 'archive',
                  child: Text(l.ruleLaterArchiveAfter),
                ),
                DropdownMenuItem(
                  value: 'trash',
                  child: Text(l.ruleLaterTrashAfter),
                ),
              ],
              onChanged: (v) => setState(() => _then = v),
            ),
          ),
          if (_then != null)
            SizedBox(
              width: 112,
              child: TextFormField(
                key: const Key('rule.later.days'),
                controller: _days,
                keyboardType: TextInputType.number,
                decoration: InputDecoration(labelText: l.ruleLaterDays),
                validator: (v) => switch (int.tryParse(v?.trim() ?? '')) {
                  final n? when n >= 1 && n <= 3650 => null,
                  _ => '1–3650',
                },
              ),
            ),
        ],
      ),
      if (_then != null)
        Padding(
          padding: const EdgeInsetsDirectional.only(start: 12, top: 4),
          child: Text(
            l.ruleLaterHint,
            style: Theme.of(context).textTheme.bodySmall,
          ),
        ),
    ],
  );

  /// The conditions, one card each.
  List<Widget> _formFields(
    AppLocalizations l,
    ThemeData t,
    RuleForm f,
    bool beta8,
  ) => [
    if (f.conditions.length > 1) ...[
      SegmentedButton<bool>(
        key: const Key('rule.match'),
        showSelectedIcon: false,
        segments: [
          ButtonSegment(value: false, label: Text(l.ruleMatchAll)),
          ButtonSegment(value: true, label: Text(l.ruleMatchAny)),
        ],
        selected: {f.any},
        onSelectionChanged: (v) => _setForm(f.conditions, any: v.first),
      ),
      const SizedBox(height: 8),
    ],
    for (final (i, c) in f.conditions.indexed)
      Card.outlined(
        key: ObjectKey(_texts[i]),
        margin: const EdgeInsets.only(bottom: 8),
        child: Padding(
          padding: const EdgeInsetsDirectional.fromSTEB(16, 4, 4, 12),
          child: Column(
            children: [
              Row(
                spacing: 8,
                children: [
                  Expanded(
                    flex: 4,
                    child: _picker(
                      'rule.field.$i',
                      RuleField.values,
                      c.field,
                      (x) => x.label(l),
                      (x) => _setCondition(i, c.copyWith(field: x)),
                    ),
                  ),
                  Expanded(
                    flex: 5,
                    child: _picker(
                      'rule.op.$i',
                      [
                        for (final o in c.field.ops)
                          if (beta8 || !o.exact || o == c.op) o,
                      ],
                      c.op,
                      (x) => x.label(l),
                      (x) => _setCondition(i, c.copyWith(op: x)),
                    ),
                  ),
                  IconButton(
                    key: Key('rule.remove.$i'),
                    tooltip: l.remove,
                    icon: const Icon(Icons.close),
                    onPressed: f.conditions.length > 1
                        ? () => _removeCondition(i)
                        : null,
                  ),
                ],
              ),
              if (c.field != RuleField.attachment)
                Padding(
                  padding: const EdgeInsetsDirectional.only(end: 12),
                  child: TextField(
                    key: Key('rule.text.$i'),
                    controller: _texts[i],
                    autocorrect: false,
                    keyboardType: switch (c.field) {
                      RuleField.size => TextInputType.number,
                      RuleField.from ||
                      RuleField.to ||
                      RuleField.cc => TextInputType.emailAddress,
                      _ => TextInputType.text,
                    },
                    decoration: InputDecoration(
                      isDense: true,
                      hintText: switch (c.field) {
                        RuleField.from ||
                        RuleField.to ||
                        RuleField.cc => l.ruleHintAddress,
                        RuleField.size => null,
                        _ => l.ruleHintWords,
                      },
                      suffixText: c.field == RuleField.size ? 'MB' : null,
                    ),
                    onChanged: (v) => _setCondition(i, c.copyWith(text: v)),
                  ),
                ),
            ],
          ),
        ),
      ),
    Text(
      l.ruleCommas,
      style: t.textTheme.bodySmall?.copyWith(
        color: t.colorScheme.onSurfaceVariant,
      ),
    ),
    Wrap(
      spacing: 8,
      children: [
        TextButton.icon(
          key: const Key('rule.condition.add'),
          onPressed: _addCondition,
          icon: const Icon(Icons.add),
          label: Text(l.ruleAddCondition),
        ),
        TextButton.icon(
          key: const Key('rule.advanced'),
          onPressed: _switchForm,
          icon: const Icon(Icons.code),
          label: Text(l.ruleAdvanced),
        ),
      ],
    ),
  ];

  Widget _picker<T>(
    String key,
    List<T> values,
    T value,
    String Function(T) label,
    ValueChanged<T> onChanged,
  ) => DropdownButtonHideUnderline(
    child: DropdownButton<T>(
      key: Key(key),
      value: value,
      isExpanded: true,
      items: [
        for (final v in values)
          DropdownMenuItem(
            value: v,
            child: Text(label(v), overflow: TextOverflow.ellipsis),
          ),
      ],
      onChanged: (v) => v == null ? null : onChanged(v),
    ),
  );

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final accounts = ref.watch(accountsProvider).value ?? const <Account>[];
    final byId = {for (final a in accounts) a.id: a};
    final targets = [
      for (final m in ref.watch(mailboxesProvider).value ?? const <Mailbox>[])
        if (_ruleTarget(m) && (_account == null || m.accountId == _account)) m,
    ];
    if (_label != null && !targets.any((m) => m.id == _label)) _label = null;
    final tabs = ref.watch(ownTabsProvider);
    final mmLabelsAsync = ref.watch(labelsProvider);
    final mmLabels = mmLabelsAsync.value ?? const <MailLabel>[];
    // A deleted label drops out once the list is in.
    if (mmLabelsAsync.hasValue && !mmLabels.any((x) => x.id == _mmLabel)) {
      _mmLabel = null;
    }
    final beta8 = ref.watch(tabsProvider).value?.quiet != null;
    // All mail, whole accounts and, under them, their single addresses.
    final places = <(String?, String?, String)>[
      (null, null, l.allAccounts),
      for (final a in accounts) ...[
        (a.id, null, a.label),
        if (beta8 && a.aliases.isNotEmpty)
          for (final x in [a.email.toLowerCase(), ...a.aliases]) (a.id, x, x),
        // One that the account has no more.
        if (a.id == _account)
          if (_address case final x?
              when !beta8 || a.aliases.isEmpty || !a.isMe(x))
            (a.id, x, x),
      ],
    ];
    Widget check(String type, String label, IconData icon) => CheckboxListTile(
      key: Key('rule.action.$type'),
      contentPadding: EdgeInsets.zero,
      secondary: Icon(icon),
      title: Text(label),
      value: _flags.contains(type),
      onChanged: (v) => setState(() {
        v == true ? _flags.add(type) : _flags.remove(type);
        // Trash and spam replace each other.
        if (v == true && type == 'trash') _flags.remove('spam');
        if (v == true && type == 'spam') _flags.remove('trash');
      }),
    );

    return Scaffold(
      appBar: AppBar(
        title: Text(widget.rule == null ? l.ruleNew : l.ruleEdit),
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 8),
            child: FilledButton(
              key: const Key('rule.save'),
              onPressed: _busy ? null : _save,
              child: Text(l.save),
            ),
          ),
        ],
      ),
      body: PageColumn(
        maxWidth: 640,
        child: Form(
          key: _form,
          child: ListView(
            padding: const EdgeInsets.all(16),
            children: [
              Text(l.ruleWhen, style: t.textTheme.titleSmall),
              const SizedBox(height: 8),
              if (_conditions case final f?)
                ..._formFields(l, t, f, beta8)
              else ...[
                TextFormField(
                  key: const Key('rule.query'),
                  controller: _query,
                  decoration: InputDecoration(
                    labelText: l.ruleSearch,
                    helperText: l.ruleQueryHint,
                    helperMaxLines: 2,
                    prefixIcon: const Icon(Icons.search),
                  ),
                ),
                ListenableBuilder(
                  listenable: _query,
                  builder: (context, _) {
                    final can = RuleForm.parse(_query.text) != null;
                    return Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        TextButton.icon(
                          key: const Key('rule.simple'),
                          onPressed: can ? _switchForm : null,
                          icon: const Icon(Icons.tune),
                          label: Text(l.ruleSimple),
                        ),
                        if (!can)
                          Text(l.ruleTooComplex, style: t.textTheme.bodySmall),
                      ],
                    );
                  },
                ),
              ],
              const SizedBox(height: 12),
              if (_preview case final p?)
                Card.filled(
                  key: const Key('rule.preview'),
                  child: Padding(
                    padding: const EdgeInsets.all(12),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          p.isEmpty
                              ? l.rulePreviewNone
                              : _previewMore
                              ? l.rulePreviewMany
                              : l.rulePreviewSome(p.length),
                          style: t.textTheme.labelLarge,
                        ),
                        for (final th in p)
                          Padding(
                            padding: const EdgeInsets.only(top: 4),
                            child: Text(
                              '${th.participants.firstOrNull ?? ''} — ${th.subject}',
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: t.textTheme.bodySmall,
                            ),
                          ),
                      ],
                    ),
                  ),
                ),
              const SizedBox(height: 12),
              DropdownButtonFormField<(String?, String?)>(
                key: const Key('rule.account'),
                initialValue: byId.containsKey(_account)
                    ? (_account, _address)
                    : (null, null),
                isExpanded: true,
                decoration: InputDecoration(labelText: l.ruleAccount),
                selectedItemBuilder: (_) => [
                  for (final (_, _, text) in places)
                    Text(text, overflow: TextOverflow.ellipsis),
                ],
                items: [
                  for (final (id, address, text) in places)
                    DropdownMenuItem(
                      key: Key('rule.account.${address ?? id ?? 'all'}'),
                      value: (id, address),
                      child: Padding(
                        padding: EdgeInsetsDirectional.only(
                          start: address == null ? 0 : 16,
                        ),
                        child: Row(
                          spacing: 12,
                          children: [
                            if (byId[id] case final a?)
                              CircleAvatar(
                                radius: address == null ? 6 : 4,
                                backgroundColor: ref
                                    .watch(addressColorsProvider)
                                    .of(
                                      address == null
                                          ? a
                                          : a.copyWith(email: address),
                                    ),
                              ),
                            Expanded(
                              child: Text(
                                text,
                                overflow: TextOverflow.ellipsis,
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                ],
                onChanged: (v) {
                  setState(() {
                    _account = v?.$1;
                    _address = v?.$2;
                  });
                  _schedulePreview();
                },
              ),
              const SizedBox(height: 24),
              Text(l.ruleThen, style: t.textTheme.titleSmall),
              const SizedBox(height: 12),
              DropdownButtonFormField<String?>(
                key: const Key('rule.label'),
                initialValue: _label,
                decoration: InputDecoration(
                  labelText: l.ruleActionLabel,
                  prefixIcon: const Icon(Icons.label_outline),
                ),
                items: [
                  DropdownMenuItem(value: null, child: Text(l.ruleNoLabel)),
                  for (final m in targets)
                    DropdownMenuItem(
                      value: m.id,
                      child: Text(
                        _account == null && accounts.length > 1
                            ? '${m.name} · ${byId[m.accountId]?.label ?? ''}'
                            : m.name,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                ],
                onChanged: (v) => setState(() => _label = v),
              ),
              const SizedBox(height: 12),
              DropdownButtonFormField<String?>(
                key: const Key('rule.mmlabel'),
                initialValue: mmLabels.any((x) => x.id == _mmLabel)
                    ? _mmLabel
                    : null,
                decoration: InputDecoration(
                  labelText: l.ruleActionMailmuxLabel,
                  prefixIcon: const Icon(Icons.sell_outlined),
                ),
                items: [
                  DropdownMenuItem(value: null, child: Text(l.ruleNoLabel)),
                  for (final x in mmLabels)
                    DropdownMenuItem(
                      value: x.id,
                      child: Text(x.name, overflow: TextOverflow.ellipsis),
                    ),
                ],
                onChanged: (v) => setState(() => _mmLabel = v),
              ),
              if (ref.watch(tabsProvider).value != null) ...[
                const SizedBox(height: 12),
                DropdownButtonFormField<String?>(
                  key: const Key('rule.tab'),
                  initialValue:
                      inboxCategories.contains(_tab) ||
                          tabs.any((t) => t.id == _tab)
                      ? _tab
                      : null,
                  decoration: InputDecoration(
                    labelText: l.ruleActionTab,
                    prefixIcon: const Icon(Icons.tab),
                  ),
                  items: [
                    DropdownMenuItem(value: null, child: Text(l.ruleNoTab)),
                    for (final t in tabOrder(tabs))
                      DropdownMenuItem(
                        value: t,
                        child: Text(
                          tabName(l, t, tabs),
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                  ],
                  onChanged: (v) => setState(() => _tab = v),
                ),
              ],
              const SizedBox(height: 12),
              DropdownButtonFormField<String?>(
                key: const Key('rule.notify'),
                initialValue: [
                  'notify',
                  'silent',
                ].where(_flags.contains).firstOrNull,
                isExpanded: true,
                decoration: InputDecoration(
                  labelText: l.ruleNotify,
                  prefixIcon: const Icon(Icons.notifications_outlined),
                ),
                items: [
                  DropdownMenuItem(child: Text(l.ruleNotifyUsual)),
                  DropdownMenuItem(
                    value: 'notify',
                    child: Text(l.ruleActionNotify),
                  ),
                  DropdownMenuItem(
                    value: 'silent',
                    child: Text(l.ruleActionSilent),
                  ),
                ],
                onChanged: (v) => setState(() {
                  _flags.removeAll(const ['notify', 'silent']);
                  if (v != null) _flags.add(v);
                }),
              ),
              if (_then != null ||
                  ref.watch(quietAccountsProvider).value != null) ...[
                const SizedBox(height: 12),
                _laterField(l),
              ],
              const SizedBox(height: 8),
              check('archive', l.ruleActionArchive, Icons.archive_outlined),
              check(
                'mark_read',
                l.ruleActionMarkRead,
                Icons.mark_email_read_outlined,
              ),
              check('star', l.ruleActionStar, Icons.star_border),
              check('trash', l.ruleActionTrash, Icons.delete_outline),
              check('spam', l.ruleActionSpam, Icons.report_outlined),
              check('webhook', l.ruleActionWebhook, Icons.webhook),
              if (_flags.contains('webhook'))
                Padding(
                  padding: const EdgeInsetsDirectional.only(start: 40),
                  child: TextFormField(
                    key: const Key('rule.webhook'),
                    controller: _hook,
                    keyboardType: TextInputType.url,
                    autocorrect: false,
                    decoration: InputDecoration(
                      labelText: l.webhookAddress,
                      hintText: 'https://',
                      helperText: l.webhookHint,
                      helperMaxLines: 4,
                      suffixIcon: _testing
                          ? const Padding(
                              padding: EdgeInsets.all(12),
                              child: SizedBox.square(
                                dimension: 24,
                                child: LoadingIndicator(),
                              ),
                            )
                          : TextButton(
                              key: const Key('rule.webhook.test'),
                              onPressed: _testHook,
                              child: Text(l.webhookTest),
                            ),
                    ),
                    validator: (v) =>
                        (Uri.tryParse(v?.trim() ?? '')?.host ?? '').isEmpty
                        ? l.webhookNeedsAddress
                        : null,
                  ),
                ),
              const Divider(height: 32),
              TextFormField(
                key: const Key('rule.name'),
                controller: _name,
                decoration: InputDecoration(
                  labelText: l.ruleName,
                  helperText: l.ruleNameHint,
                ),
              ),
              const SizedBox(height: 8),
              SwitchListTile(
                key: const Key('rule.applyExisting'),
                contentPadding: EdgeInsets.zero,
                title: Text(l.ruleApplyExisting),
                value: _applyExisting,
                onChanged: (v) => setState(() => _applyExisting = v),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
