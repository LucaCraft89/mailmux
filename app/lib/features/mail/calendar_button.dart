import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../settings/calendar_screen.dart';

/// The toast for what became of an event.
String calendarToast(AppLocalizations l, CalendarResult r) {
  final name = r.calendar;
  if (r.movedFrom case final from?) return l.calendarMoved(from, name);
  return switch (r.result) {
    'added' => l.calendarAdded(name),
    'updated' => l.calendarUpdated(name),
    'removed' => l.calendarRemoved(name),
    'outdated' => l.calendarOutdated(name),
    'unsupported' => l.calendarUnsupported,
    'managed' => l.calendarManaged(name),
    _ => l.calendarAbsent(name),
  };
}

/// A small arrow with all the calendars, to choose another than the usual
/// one. Nothing when there is only one.
class CalendarMenu extends ConsumerWidget {
  const CalendarMenu({super.key, required this.onChosen, this.color});
  final void Function(CalendarChoice, String name)? onChosen;
  final Color? color;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final targets = ref.watch(calendarsProvider).value ?? const [];
    // Servers from before there could be several know no choice.
    if (targets.any((t) => t.id.isEmpty) ||
        targets.fold(0, (n, t) => n + t.calendars.length) < 2) {
      return const SizedBox.shrink();
    }
    final t = Theme.of(context);
    return PopupMenuButton<(CalendarChoice, String)>(
      tooltip: context.l10n.calendarOther,
      enabled: onChosen != null,
      icon: Icon(Icons.arrow_drop_down, color: color),
      onSelected: (c) => onChosen?.call(c.$1, c.$2),
      itemBuilder: (context) => [
        for (final a in targets) ...[
          PopupMenuItem(
            enabled: false,
            height: 36,
            child: Text(
              '${a.host} · ${a.username}',
              overflow: TextOverflow.ellipsis,
              style: t.textTheme.labelMedium?.copyWith(
                color: t.colorScheme.onSurfaceVariant,
              ),
            ),
          ),
          for (final c in a.calendars)
            PopupMenuItem(
              value: ((target: a.id, calendar: c.url), c.name),
              child: Text(c.name, overflow: TextOverflow.ellipsis),
            ),
        ],
      ],
    );
  }
}

/// "Add to calendar" for the invitation in a message, or for its booking
/// number [booking]; "Remove from calendar" when it is [cancelled].
class CalendarButton extends ConsumerStatefulWidget {
  const CalendarButton({
    super.key,
    required this.messageId,
    required this.cancelled,
    this.booking,
    this.auto,
    this.declined = false,
  });
  final String messageId;
  final bool cancelled;
  final int? booking;

  /// The calendar this was already brought to on its own.
  final String? auto;

  /// The user declined, so it is taken out again.
  final bool declined;

  @override
  ConsumerState<CalendarButton> createState() => _CalendarButtonState();
}

class _CalendarButtonState extends ConsumerState<CalendarButton> {
  bool _busy = false;

  /// Adds the event to the calendar, or takes a cancelled one out. Without
  /// a calendar it opens the page to connect one.
  Future<void> _run([CalendarChoice? to]) async {
    final l = context.l10n;
    final toasts = context.toasts;
    setState(() => _busy = true);
    try {
      final r = await ref
          .read(apiProvider)
          .eventToCalendar(widget.messageId, booking: widget.booking, to: to);
      toasts.show(calendarToast(l, r));
    } on ApiException catch (e) {
      if (e.message != 'no_calendar') {
        toasts.error(describeError(l, e));
      } else if (mounted) {
        await Navigator.of(
          context,
        ).push(MaterialPageRoute<void>(builder: (_) => const CalendarScreen()));
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final n = widget.booking;
    if (widget.auto case final name?) {
      return Padding(
        // Booking cards shift this left to line up the button's icon.
        padding: EdgeInsets.fromLTRB(n == null ? 0 : 12, 8, 0, 4),
        child: Text(
          widget.cancelled || widget.declined
              ? l.calendarAutoRemoved(name)
              : l.calendarAutoAdded(name),
          key: Key(n == null ? 'invite.auto' : 'booking.$n.auto'),
          style: Theme.of(context).textTheme.bodyMedium?.copyWith(
            color: widget.cancelled ? cs.onErrorContainer : cs.onSurface,
          ),
        ),
      );
    }
    final color = widget.cancelled ? cs.onErrorContainer : cs.onSurface;
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Flexible(
          child: TextButton.icon(
            key: Key(n == null ? 'invite.calendar' : 'booking.$n.calendar'),
            style: TextButton.styleFrom(foregroundColor: color),
            onPressed: _busy ? null : _run,
            icon: Icon(
              widget.cancelled
                  ? Icons.event_busy_outlined
                  : Icons.event_available_outlined,
            ),
            label: Text(widget.cancelled ? l.calendarRemove : l.calendarAdd),
          ),
        ),
        // A cancelled event is taken out of where it is.
        if (!widget.cancelled)
          CalendarMenu(
            key: Key(n == null ? 'invite.calendars' : 'booking.$n.calendars'),
            color: color,
            onChosen: _busy ? null : (to, _) => _run(to),
          ),
      ],
    );
  }
}
