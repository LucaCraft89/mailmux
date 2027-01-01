import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import 'calendar_button.dart';
import 'mail_controllers.dart';
import '../theme/theme_settings.dart';

/// When an event is: "Thu, Dec 24, 2026, 18:00 – 19:30".
String inviteTime(Invite i, {required String locale, required String allDay}) =>
    eventTime(i.start, i.end, i.allDay ? allDay : null, locale);

/// [allDay] is what to call a single whole day; null when it has hours.
String eventTime(
  DateTime? start,
  DateTime? end,
  String? allDay,
  String locale,
) {
  if (start == null) return '';
  final day = DateFormat.yMMMEd(locale);
  if (allDay != null) {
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
  const InviteCard({
    super.key,
    required this.invite,
    this.messageId,
    this.auto,
  });

  /// The calendar it went to on its own.
  final String? auto;
  final Invite invite;

  /// The message to answer; null when answering is not offered.
  final String? messageId;

  @override
  ConsumerState<InviteCard> createState() => _InviteCardState();
}

class _InviteCardState extends ConsumerState<InviteCard> {
  Invite get invite => widget.invite;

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

  Future<void> _join(Uri call) async {
    final l = context.l10n;
    final toasts = context.toasts;
    var ok = false;
    try {
      ok = await launchUrl(call, mode: LaunchMode.externalApplication);
    } catch (_) {
      // No app for it.
    }
    if (!ok) toasts.error(l.errorUnexpected);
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
        borderRadius: Corners.of(context, 12),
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
              if (i.occurrence)
                line(Icons.event_repeat_outlined, l.inviteOccurrence),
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
              if (i.replaced case final later?)
                line(
                  Icons.update,
                  [
                    later.cancelled
                        ? l.inviteCancelledLater
                        : l.inviteChangedLater,
                    if (later.date case final d?)
                      '(${formatFullDate(d, locale: Localizations.localeOf(context).toString())})',
                  ].join(' '),
                ),
              if (i.join case final call?
                  when i.replaced == null &&
                      const {'request', 'publish'}.contains(i.method) &&
                      !i.over(DateTime.now()))
                Padding(
                  padding: const EdgeInsets.only(top: 12),
                  child: Align(
                    alignment: AlignmentDirectional.centerStart,
                    child: FilledButton.icon(
                      key: const Key('invite.join'),
                      onPressed: () => _join(call),
                      icon: const Icon(Icons.videocam_outlined, size: 20),
                      label: Text(l.inviteJoin(call.host)),
                    ),
                  ),
                ),
              if (widget.messageId case final id?
                  when i.answerFrom != null &&
                      i.organizer != null &&
                      i.replaced == null)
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
                  when (i.start != null || cancelled) && i.replaced == null)
                if (const {'request', 'publish', 'cancel'}.contains(i.method))
                  CalendarButton(
                    messageId: id,
                    cancelled: cancelled,
                    auto: widget.auto,
                    declined: i.answer == 'declined',
                  ),
            ],
          ),
        ),
      ),
    );
  }
}
