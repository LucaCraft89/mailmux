import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../settings/rule_form.dart';
import '../settings/rules_screen.dart';

const _kinds = ['notify', 'silent'];

/// The rule that only says whether mail from [address] notifies.
MailRule? senderNotice(List<MailRule> rules, String address) => rules
    .where(
      (r) =>
          r.query.toLowerCase() == 'from:=${address.toLowerCase()}' &&
          r.accountId == null &&
          r.actions.length == 1 &&
          _kinds.contains(r.actions.single.type),
    )
    .firstOrNull;

/// Asks whether mail from [sender] notifies. The answer is a rule
/// like any other.
Future<void> chooseSenderNotice(
  BuildContext context,
  WidgetRef ref,
  String sender,
) async {
  final l = context.l10n;
  final toasts = context.toasts;
  final container = ProviderScope.containerOf(context, listen: false);
  final api = container.read(apiProvider);
  final address = sender.toLowerCase();
  try {
    final old = senderNotice(await api.rules(), address);
    final now = old != null && old.enabled ? old.actions.single.type : 'usual';
    if (!context.mounted) return;
    final picked = await showDialog<String>(
      context: context,
      builder: (ctx) => SimpleDialog(
        title: Text(l.senderNoticeTitle),
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(24, 0, 24, 8),
            child: Text(address),
          ),
          for (final (kind, icon, text) in [
            ('usual', Icons.notifications_outlined, l.ruleNotifyUsual),
            ('notify', Icons.notifications_active_outlined, l.ruleActionNotify),
            ('silent', Icons.notifications_off_outlined, l.ruleActionSilent),
          ])
            ListTile(
              key: Key('sender.notice.$kind'),
              contentPadding: const EdgeInsets.symmetric(horizontal: 24),
              leading: Icon(icon),
              title: Text(text),
              selected: kind == now,
              trailing: kind == now ? const Icon(Icons.check) : null,
              onTap: () => Navigator.pop(ctx, kind),
            ),
          const Divider(),
          ListTile(
            key: const Key('sender.notice.some'),
            contentPadding: const EdgeInsets.symmetric(horizontal: 24),
            leading: const Icon(Icons.rule),
            title: Text(l.senderNoticeSome),
            subtitle: Text(l.senderNoticeSomeHint),
            onTap: () => Navigator.pop(ctx, 'some'),
          ),
        ],
      ),
    );
    if (picked == null || picked == now) return;
    if (picked == 'some') {
      if (context.mounted) {
        await editRule(
          context,
          ref,
          form: RuleForm([
            RuleCondition(RuleField.from, RuleOp.equals, address),
            const RuleCondition(RuleField.subject, RuleOp.lacks),
          ]),
          actions: const [RuleAction('silent')],
        );
      }
      return;
    }
    if (picked == 'usual') {
      if (old != null) await api.deleteRule(old.id);
    } else {
      final input = MailRule.input(
        name: old?.name ?? address,
        enabled: true,
        query: 'from:=$address',
        accountId: null,
        address: null,
        actions: [RuleAction(picked)],
      );
      old == null
          ? await api.createRule(input)
          : await api.updateRule(old.id, input);
    }
    container.invalidate(rulesProvider);
    toasts.show(switch (picked) {
      'notify' => l.senderNoticeAlways(address),
      'silent' => l.senderNoticeNever(address),
      _ => l.senderNoticeUsual(address),
    });
  } on ApiException catch (e) {
    toasts.error(describeError(l, e));
  }
}
