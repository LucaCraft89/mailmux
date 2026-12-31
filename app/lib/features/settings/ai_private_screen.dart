import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../ai/ai.dart';
import '../auth/session_controller.dart';
import '../mail/labels.dart';
import '../../core/widgets/page_column.dart';
import '../../core/widgets/loading.dart';

/// Null on a server that predates it.
final aiPrivateProvider = FutureProvider.autoDispose<AiPrivate?>((ref) async {
  try {
    return await ref.watch(apiProvider).aiPrivate();
  } on NotFoundException {
    return null;
  }
});

/// Settings › Keep mail from AI. Every change is saved at once.
class AiPrivateScreen extends ConsumerStatefulWidget {
  const AiPrivateScreen({super.key});

  @override
  ConsumerState<AiPrivateScreen> createState() => _AiPrivateScreenState();
}

class _AiPrivateScreenState extends ConsumerState<AiPrivateScreen> {
  final _who = TextEditingController();
  bool _busy = false;

  @override
  void dispose() {
    _who.dispose();
    super.dispose();
  }

  Future<bool> _save(AiPrivate p) async {
    final l = context.l10n;
    final toasts = context.toasts;
    setState(() => _busy = true);
    try {
      await ref.read(apiProvider).setAiPrivate(p);
      ref.invalidate(aiPrivateProvider);
      await ref.read(aiPrivateProvider.future);
      return true;
    } on BadRequestException {
      toasts.error(l.aiPrivateBadPerson);
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
    return false;
  }

  Future<void> _add(AiPrivate p) async {
    final who = _who.text.trim();
    if (who.isEmpty || _busy) return;
    if (await _save(p.copyWith(people: [...p.people, who]))) _who.clear();
  }

  static List<String> _with(List<String> l, String x, bool on) => [
    for (final y in l)
      if (y != x) y,
    if (on) x,
  ];

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final async = ref.watch(aiPrivateProvider);
    return Scaffold(
      appBar: AppBar(title: Text(l.aiPrivateTitle)),
      body: switch (async) {
        AsyncValue(hasValue: true, value: null) => Center(
          child: Text(l.featureNotOnServer),
        ),
        AsyncValue(value: final p?) => _body(context, p),
        AsyncValue(:final error?) => Center(
          child: Text(describeError(l, error)),
        ),
        _ => const Loading(),
      },
    );
  }

  Widget _body(BuildContext context, AiPrivate p) {
    final l = context.l10n;
    final t = Theme.of(context);
    final accounts = ref.watch(accountsProvider).value ?? const <Account>[];
    final aliases = {for (final a in accounts) ...a.aliases};
    final labels = ref.watch(labelsProvider).value ?? const <MailLabel>[];
    final ai = ref.watch(aiStatusProvider).value;
    final own = {
      if (ai case final a? when a.own) a.model,
      if (ai?.writing case final w? when w.own) w.model,
    };
    Widget title(String s) => Padding(
      padding: const EdgeInsets.fromLTRB(16, 24, 16, 8),
      child: Text(s, style: t.textTheme.titleSmall),
    );
    return PageColumn(
      maxWidth: 640,
      child: ListView(
        padding: const EdgeInsets.only(bottom: 24),
        children: [
          SizedBox(
            height: 4,
            child: _busy ? const LinearProgressIndicator() : null,
          ),
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 12, 16, 0),
            child: Text(l.aiPrivateIntro),
          ),
          if (own.isNotEmpty)
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
              child: Text(
                l.aiPrivateOwn(own.join(', ')),
                key: const Key('aiPrivate.own'),
                style: t.textTheme.bodySmall,
              ),
            ),
          title(l.aiPrivatePeople),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 16),
            child: TextField(
              key: const Key('aiPrivate.who'),
              controller: _who,
              keyboardType: TextInputType.emailAddress,
              autocorrect: false,
              onSubmitted: (_) => _add(p),
              decoration: InputDecoration(
                hintText: l.aiPrivatePersonHint,
                suffixIcon: IconButton(
                  key: const Key('aiPrivate.add'),
                  tooltip: l.aiPrivateAdd,
                  icon: const Icon(Icons.add),
                  onPressed: () => _add(p),
                ),
              ),
            ),
          ),
          for (final who in p.people)
            if (!aliases.contains(who))
              ListTile(
                key: Key('aiPrivate.person.$who'),
                leading: Icon(
                  who.startsWith('@') ? Icons.domain : Icons.person_outline,
                ),
                title: Text(who),
                trailing: IconButton(
                  tooltip: l.remove,
                  icon: const Icon(Icons.close),
                  onPressed: _busy
                      ? null
                      : () => _save(
                          p.copyWith(people: _with(p.people, who, false)),
                        ),
                ),
              ),
          if (labels.isNotEmpty) title(l.aiPrivateLabels),
          for (final x in labels)
            CheckboxListTile(
              key: Key('aiPrivate.label.${x.id}'),
              secondary: const Icon(Icons.label_outline),
              title: Text(x.name),
              value: p.labelIds.contains(x.id),
              onChanged: _busy
                  ? null
                  : (on) => _save(
                      p.copyWith(labelIds: _with(p.labelIds, x.id, on!)),
                    ),
            ),
          if (accounts.isNotEmpty) title(l.aiPrivateAccounts),
          for (final a in accounts) ...[
            CheckboxListTile(
              key: Key('aiPrivate.account.${a.id}'),
              secondary: const Icon(Icons.alternate_email),
              title: Text(a.email),
              value: p.accountIds.contains(a.id),
              onChanged: _busy
                  ? null
                  : (on) => _save(
                      p.copyWith(accountIds: _with(p.accountIds, a.id, on!)),
                    ),
            ),
            // Kept as people: mail from or to them.
            for (final x in a.aliases)
              CheckboxListTile(
                key: Key('aiPrivate.address.$x'),
                dense: true,
                contentPadding: const EdgeInsetsDirectional.only(
                  start: 56,
                  end: 24,
                ),
                title: Text(x, overflow: TextOverflow.ellipsis),
                value: p.accountIds.contains(a.id) || p.people.contains(x),
                onChanged: _busy || p.accountIds.contains(a.id)
                    ? null
                    : (on) =>
                          _save(p.copyWith(people: _with(p.people, x, on!))),
              ),
          ],
        ],
      ),
    );
  }
}
