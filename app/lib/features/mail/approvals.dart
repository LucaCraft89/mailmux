import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../auth/session_controller.dart';
import '../compose/compose_draft.dart';
import '../compose/compose_screen.dart';
import '../compose/outbox.dart';
import '../compose/send_toasts.dart';
import '../live/live_events.dart';
import 'mail_controllers.dart';
import '../theme/theme_settings.dart';

/// Messages an assistant asks to send, newest first. Empty on servers that
/// predate this (they answer with all drafts).
final approvalsProvider = FutureProvider.autoDispose<List<Draft>>((ref) async {
  ref.watch(liveEventsProvider.select((s) => s.revision));
  try {
    final all = await ref.watch(apiProvider).listDrafts(asked: true);
    return [
      for (final d in all)
        if (d.askedBy != null) d,
    ];
  } on NotFoundException {
    return const [];
  }
});

/// Requests the user put off in this session.
final _putOffProvider = NotifierProvider<_PutOff, Set<String>>(_PutOff.new);

class _PutOff extends Notifier<Set<String>> {
  @override
  Set<String> build() => const {};
  void add(Iterable<String> ids) => state = {...state, ...ids};
}

/// "An assistant asks to send a message" above the panes, until the user
/// decides or puts it off; it stays in Drafts meanwhile.
class ApprovalBanner extends ConsumerWidget {
  const ApprovalBanner({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final putOff = ref.watch(_putOffProvider);
    final waiting = [
      for (final d in ref.watch(approvalsProvider).value ?? const <Draft>[])
        if (!putOff.contains(d.id)) d,
    ];
    Widget? banner;
    if (waiting.isNotEmpty) {
      final first = waiting.last; // the oldest
      banner = MaterialBanner(
        key: const Key('banner.approval'),
        backgroundColor: cs.tertiaryContainer,
        leading: Icon(Icons.approval_outlined, color: cs.onTertiaryContainer),
        content: Text(
          waiting.length == 1
              ? l.approvalOne(
                  first.askedBy!,
                  first.to.map((a) => _split(a).$1).join(', '),
                )
              : l.approvalMany(waiting.length),
          maxLines: 3,
          overflow: TextOverflow.ellipsis,
          style: TextStyle(color: cs.onTertiaryContainer),
        ),
        actions: [
          TextButton(
            key: const Key('banner.approval.later'),
            onPressed: () => ref
                .read(_putOffProvider.notifier)
                .add(waiting.map((d) => d.id)),
            child: Text(l.later),
          ),
          FilledButton.tonal(
            key: const Key('banner.approval.review'),
            onPressed: () => reviewMessage(context, first),
            child: Text(l.approvalReview),
          ),
        ],
      );
    }
    return AnimatedSize(
      duration: const Duration(milliseconds: 250),
      child: banner ?? const SizedBox(width: double.infinity),
    );
  }
}

/// `Name <a@b.example>` as its address and name: the assistant chose the
/// name, so the address comes first.
(String, String) _split(String recipient) {
  final m = RegExp(r'^(.*)<([^<>]+)>\s*$').firstMatch(recipient);
  if (m == null) return (recipient.trim(), '');
  return (m[2]!.trim(), m[1]!.replaceAll('"', '').trim());
}

/// Shows the whole message an assistant asks to send, to send, edit or
/// discard it.
Future<void> reviewMessage(BuildContext context, Draft draft) {
  final reopen = composeOpener(context);
  return showDialog<void>(
    context: context,
    builder: (_) => _ReviewDialog(draft: draft, reopen: reopen),
  );
}

class _ReviewDialog extends ConsumerStatefulWidget {
  const _ReviewDialog({required this.draft, required this.reopen});
  final Draft draft;
  final ComposeOpener reopen;

  @override
  ConsumerState<_ReviewDialog> createState() => _ReviewDialogState();
}

class _ReviewDialogState extends ConsumerState<_ReviewDialog> {
  bool _busy = false;

  Draft get _d => widget.draft;

  /// Runs [act] and closes; stays open if it fails for now.
  Future<void> _decide(Future<void> Function() act) async {
    final l = context.l10n;
    final toasts = context.toasts;
    final navigator = Navigator.of(context);
    setState(() => _busy = true);
    var close = true;
    try {
      await act();
    } on NotFoundException {
      toasts.error(l.approvalGone);
    } on ConflictException {
      toasts.error(l.approvalGone);
    } on ApiException catch (e) {
      close = false;
      toasts.error(describeError(l, e));
    }
    if (!mounted) return;
    ref.invalidate(approvalsProvider);
    ref.invalidate(mailmuxDraftsProvider);
    if (close) {
      navigator.pop();
    } else {
      setState(() => _busy = false);
    }
  }

  Future<void> _send() {
    final l = context.l10n;
    final locale = Localizations.localeOf(context).toLanguageTag();
    return _decide(() async {
      final result = await ref
          .read(apiProvider)
          .sendDraft(
            _d.id,
            revision: _d.revision,
            delaySecs: ref.read(undoSendSecsProvider),
          );
      if (result.outboxId != null) ref.invalidate(outboxProvider);
      ref
          .read(sendToastsProvider)
          .start(
            result: result,
            reopen: widget.reopen,
            l: l,
            locale: locale,
            scheduled: false,
          );
    });
  }

  Future<void> _discard() {
    final toasts = context.toasts;
    final said = context.l10n.draftDiscarded;
    return _decide(() async {
      await ref.read(apiProvider).deleteDraft(_d.id);
      toasts.show(said, icon: Icons.delete_outline);
    });
  }

  void _edit() {
    Navigator.of(context).pop();
    widget.reopen(ComposeDraft.fromDraft(_d));
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final cs = t.colorScheme;
    final muted = t.textTheme.bodySmall?.copyWith(color: cs.onSurfaceVariant);
    final from = [
      for (final a in ref.watch(accountsProvider).value ?? const <Account>[])
        if (a.id == _d.accountId) a.email,
    ].join();
    Widget row(String label, List<String> values) => Padding(
      padding: const EdgeInsets.only(bottom: 6),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.baseline,
        textBaseline: TextBaseline.alphabetic,
        children: [
          SizedBox(width: 64, child: Text(label, style: muted)),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                for (final (address, name) in values.map(_split))
                  Text.rich(
                    TextSpan(
                      text: address,
                      children: [
                        if (name.isNotEmpty)
                          TextSpan(text: '  $name', style: muted),
                      ],
                    ),
                  ),
              ],
            ),
          ),
        ],
      ),
    );
    return AlertDialog(
      key: const Key('approval.dialog'),
      scrollable: true,
      title: Text(l.approvalTitle),
      content: SizedBox(
        width: 520,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(l.approvalFrom(_d.askedBy ?? ''), style: muted),
            const SizedBox(height: 12),
            if (_d.newRecipients.isNotEmpty) ...[
              Container(
                key: const Key('approval.newRecipients'),
                width: double.infinity,
                padding: const EdgeInsets.all(12),
                decoration: BoxDecoration(
                  color: cs.errorContainer,
                  borderRadius: Corners.of(context, 12),
                ),
                child: Text(
                  l.approvalNewRecipients(_d.newRecipients.join(', ')),
                  style: TextStyle(color: cs.onErrorContainer),
                ),
              ),
              const SizedBox(height: 12),
            ],
            if (from.isNotEmpty) row(l.fromLabel, [from]),
            row(l.toLabel, _d.to),
            if (_d.cc.isNotEmpty) row(l.ccLabel, _d.cc),
            if (_d.bcc.isNotEmpty) row(l.bccLabel, _d.bcc),
            const Divider(),
            Text(
              _d.subject.isEmpty ? l.noSubject : _d.subject,
              style: t.textTheme.titleMedium,
            ),
            const SizedBox(height: 8),
            SelectableText(_d.text, key: const Key('approval.text')),
          ],
        ),
      ),
      actions: [
        TextButton(
          key: const Key('approval.discard'),
          onPressed: _busy ? null : _discard,
          child: Text(l.discard),
        ),
        TextButton(
          key: const Key('approval.edit'),
          onPressed: _busy ? null : _edit,
          child: Text(l.edit),
        ),
        FilledButton(
          key: const Key('approval.send'),
          onPressed: _busy ? null : _send,
          child: Text(l.send),
        ),
      ],
    );
  }
}
