import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../settings/calendar_screen.dart';
import 'mail_controllers.dart';

/// When an event is: "Thu, Dec 24, 2026, 18:00 – 19:30".
String inviteTime(Invite i, {required String locale, required String allDay}) {
  final start = i.start;
  if (start == null) return '';
  final end = i.end;
  final day = DateFormat.yMMMEd(locale);
  if (i.allDay) {
    return end == null
        ? '${day.format(start)}, $allDay'
        : '${day.format(start)} – ${day.format(end)}';
  }
  final hour = DateFormat.Hm(locale);
  String full(DateTime t) => '${day.format(t)}, ${hour.format(t)}';
  if (end == null || !end.isAfter(start)) return full(start);
  return DateUtils.isSameDay(start, end)
      ? '${full(start)} – ${hour.format(end)}'
      : '${full(start)} – ${full(end)}';
}

/// The event a message invites to, changes or cancels.
class InviteCard extends ConsumerStatefulWidget {
  const InviteCard({super.key, required this.invite, this.messageId});
  final Invite invite;

  /// The message to answer; null when answering is not offered.
  final String? messageId;

  @override
  ConsumerState<InviteCard> createState() => _InviteCardState();
}

class _InviteCardState extends ConsumerState<InviteCard> {
  Invite get invite => widget.invite;

  bool _calendarBusy = false;

  /// The answer on its way.
  String? _sending;

  Future<void> _answer(String messageId, String answer) async {
    final l = context.l10n;
    final toasts = context.toasts;
    final organizer = invite.organizer!;
    final title = invite.title ?? '';
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(l.inviteAnswerTitle),
        // The address, not the name: anyone can call themselves anything.
        content: Text(
          l.inviteAnswerText(organizer.address, invite.answerFrom!),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(false),
            child: Text(l.cancel),
          ),
          FilledButton(
            key: const Key('invite.confirm'),
            onPressed: () => Navigator.of(context).pop(true),
            child: Text(_label(l, answer)),
          ),
        ],
      ),
    );
    if (ok != true || !mounted) return;
    setState(() => _sending = answer);
    try {
      await ref
          .read(apiProvider)
          .answerInvite(
            messageId,
            answer,
            subject: switch (answer) {
              'accepted' => l.inviteSubjectAccepted(title),
              'declined' => l.inviteSubjectDeclined(title),
              _ => l.inviteSubjectTentative(title),
            },
          );
      toasts.show(l.inviteAnswerSent(organizer.label));
      if (mounted) ref.invalidate(messageBodyProvider(messageId));
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    } finally {
      if (mounted) setState(() => _sending = null);
    }
  }

  /// Adds the event to the calendar, or takes a cancelled one out. Without
  /// a calendar it opens the page to connect one.
  Future<void> _calendar(String messageId) async {
    final l = context.l10n;
    final toasts = context.toasts;
    setState(() => _calendarBusy = true);
    try {
      final r = await ref.read(apiProvider).inviteToCalendar(messageId);
      final name = r.calendar;
      toasts.show(switch (r.result) {
        'added' => l.calendarAdded(name),
        'updated' => l.calendarUpdated(name),
        'removed' => l.calendarRemoved(name),
        'outdated' => l.calendarOutdated(name),
        _ => l.calendarAbsent(name),
      });
    } on ApiException catch (e) {
      if (e.message != 'no_calendar') {
        toasts.error(describeError(l, e));
      } else if (mounted) {
        await Navigator.of(
          context,
        ).push(MaterialPageRoute<void>(builder: (_) => const CalendarScreen()));
      }
    } finally {
      if (mounted) setState(() => _calendarBusy = false);
    }
  }

  String _label(AppLocalizations l, String answer) => switch (answer) {
    'accepted' => l.inviteAccept,
    'declined' => l.inviteDecline,
    _ => l.inviteMaybe,
  };

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final i = invite;
    final cancelled = i.method == 'cancel';
    final fg = cancelled ? cs.onErrorContainer : cs.onSurface;
    final when = inviteTime(
      i,
      locale: Localizations.localeOf(context).toString(),
      allDay: l.inviteAllDay,
    );
    // A reply lists only who answers.
    final answers = i.method == 'reply'
        ? [
            for (final a in i.attendees)
              ?switch (a.status) {
                'accepted' => l.inviteAccepted(a.label),
                'declined' => l.inviteDeclined(a.label),
                'tentative' => l.inviteTentative(a.label),
                _ => null,
              },
          ]
        : const <String>[];
    const shown = 5;
    final names = i.attendees.take(shown).map((a) => a.label).join(', ');

    Widget line(IconData icon, String text) => Padding(
      padding: const EdgeInsets.only(top: 6),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Icon(icon, size: 18, color: fg),
          const SizedBox(width: 10),
          Expanded(
            child: Text(
              text,
              style: theme.textTheme.bodyMedium?.copyWith(color: fg),
            ),
          ),
        ],
      ),
    );

    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: Material(
        key: const Key('invite'),
        color: cancelled ? cs.errorContainer : cs.surfaceContainerHigh,
        borderRadius: BorderRadius.circular(12),
        child: Padding(
          padding: const EdgeInsets.all(12),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text(switch (i.method) {
                'request' => l.inviteRequest,
                'cancel' => l.inviteCancelled,
                'reply' => l.inviteReply,
                'counter' => l.inviteCounter,
                _ => l.invitePublish,
              }, style: theme.textTheme.labelMedium?.copyWith(color: fg)),
              if (i.title case final title?)
                Text(
                  title,
                  style: theme.textTheme.titleMedium?.copyWith(
                    color: fg,
                    decoration: cancelled ? TextDecoration.lineThrough : null,
                  ),
                ),
              for (final a in answers) line(Icons.how_to_reg_outlined, a),
              if (when.isNotEmpty) line(Icons.schedule, when),
              if (i.timeZone case final zone?)
                line(Icons.public, l.inviteOtherZone(zone)),
              if (i.repeats case final r?)
                line(Icons.repeat, switch (r) {
                  'daily' => l.repeatsDaily,
                  'weekly' => l.repeatsWeekly,
                  'monthly' => l.repeatsMonthly,
                  'yearly' => l.repeatsYearly,
                  _ => l.repeatsOther,
                }),
              if (i.location case final place?)
                line(Icons.place_outlined, place),
              if (i.organizer case final o?)
                line(Icons.person_outline, l.inviteOrganizer(o.label)),
              if (i.method != 'reply' && i.attendees.isNotEmpty)
                line(
                  Icons.group_outlined,
                  l.inviteGuests(
                    i.attendees.length,
                    i.attendees.length > shown ? '$names, …' : names,
                  ),
                ),
              if (i.more > 0) line(Icons.event_note, l.inviteMore(i.more)),
              if (widget.messageId case final id?
                  when i.answerFrom != null && i.organizer != null)
                Padding(
                  padding: const EdgeInsets.only(top: 12),
                  child: Wrap(
                    spacing: 8,
                    runSpacing: 8,
                    children: [
                      for (final a in ['accepted', 'tentative', 'declined'])
                        ChoiceChip(
                          key: Key('invite.$a'),
                          label: Text(_label(l, a)),
                          selected: (_sending ?? i.answer) == a,
                          onSelected: _sending != null
                              ? null
                              : (_) => _answer(id, a),
                        ),
                    ],
                  ),
                ),
              if (widget.messageId case final id?
                  when i.start != null || cancelled)
                if (const {'request', 'publish', 'cancel'}.contains(i.method))
                  Align(
                    alignment: AlignmentDirectional.centerStart,
                    child: TextButton.icon(
                      key: const Key('invite.calendar'),
                      style: TextButton.styleFrom(foregroundColor: fg),
                      onPressed: _calendarBusy ? null : () => _calendar(id),
                      icon: Icon(
                        cancelled
                            ? Icons.event_busy_outlined
                            : Icons.event_available_outlined,
                      ),
                      label: Text(cancelled ? l.calendarRemove : l.calendarAdd),
                    ),
                  ),
            ],
          ),
        ),
      ),
    );
  }
}
