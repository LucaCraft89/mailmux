import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../live/live_events.dart';
import 'snooze.dart';

/// Sent messages to come up again when nobody answers. Empty on servers that
/// predate this.
final followUpsProvider = FutureProvider.autoDispose<List<FollowUp>>((
  ref,
) async {
  ref.watch(liveEventsProvider.select((s) => s.revision));
  try {
    return await ref.watch(apiProvider).followUps();
  } on ApiException {
    return const [];
  }
});

Future<void> _remove(BuildContext context, WidgetRef ref, FollowUp f) async {
  final l = context.l10n;
  final toasts = context.toasts;
  try {
    await ref.read(apiProvider).removeFollowUp(f.id);
  } on NotFoundException {
    // Gone already.
  } on ApiException catch (e) {
    toasts.error(describeError(l, e));
    return;
  }
  if (context.mounted) ref.invalidate(followUpsProvider);
}

/// "Nobody answered …" above the panes, one message at a time, until it is
/// answered or the user is done with it.
class FollowUpBanner extends ConsumerWidget {
  const FollowUpBanner({required this.onOpen, super.key});

  final void Function(String threadId, String subject) onOpen;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final locale = Localizations.localeOf(context).toLanguageTag();
    final raised = [
      for (final f in ref.watch(followUpsProvider).value ?? const <FollowUp>[])
        if (f.raised) f,
    ];
    Widget? banner;
    if (raised.isNotEmpty) {
      final f = raised.first;
      final subject = f.subject.isEmpty ? l.noSubject : f.subject;
      final thread = f.threadId;
      banner = MaterialBanner(
        key: const Key('banner.followUp'),
        backgroundColor: cs.secondaryContainer,
        leading: Icon(
          Icons.notifications_active_outlined,
          color: cs.onSecondaryContainer,
        ),
        content: Text.rich(
          TextSpan(
            children: [
              TextSpan(
                text: l.noAnswerTo(subject),
                style: const TextStyle(fontWeight: FontWeight.w600),
              ),
              TextSpan(
                text:
                    '\n${l.noAnswerSent(f.recipients.join(', '), formatFullDate(f.sentAt, locale: locale))}',
              ),
              if (raised.length > 1)
                TextSpan(text: '\n${l.noAnswerMore(raised.length - 1)}'),
            ],
          ),
          maxLines: 5,
          overflow: TextOverflow.ellipsis,
          style: TextStyle(color: cs.onSecondaryContainer),
        ),
        actions: [
          TextButton(
            key: const Key('banner.followUp.done'),
            onPressed: () => _remove(context, ref, f),
            child: Text(l.noAnswerDone),
          ),
          if (thread != null)
            FilledButton(
              key: const Key('banner.followUp.open'),
              onPressed: () => onOpen(thread, f.subject),
              child: Text(l.noAnswerOpen),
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

/// Under a sent message: when it comes up again, and a way to call it off.
class FollowUpLine extends ConsumerWidget {
  const FollowUpLine({required this.messageId, super.key});

  final String messageId;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final f = (ref.watch(followUpsProvider).value ?? const <FollowUp>[])
        .where((f) => f.messageId == messageId && !f.raised)
        .firstOrNull;
    if (f == null) return const SizedBox.shrink();
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final locale = Localizations.localeOf(context).toLanguageTag();
    return Row(
      key: const Key('followUp.line'),
      children: [
        Icon(
          Icons.notifications_active_outlined,
          size: 18,
          color: cs.onSurfaceVariant,
        ),
        const SizedBox(width: 8),
        Expanded(
          child: Text(
            l.remindWaiting(formatSnooze(f.due.toLocal(), locale: locale)),
            style: Theme.of(context).textTheme.bodySmall
                ?.copyWith(color: cs.onSurfaceVariant),
          ),
        ),
        TextButton(
          key: const Key('followUp.cancel'),
          onPressed: () => _remove(context, ref, f),
          child: Text(l.remindCancel),
        ),
      ],
    );
  }
}
