import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../l10n/l10n.dart';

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
class InviteCard extends StatelessWidget {
  const InviteCard({super.key, required this.invite});
  final Invite invite;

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
            ],
          ),
        ),
      ),
    );
  }
}
