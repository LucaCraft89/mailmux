import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../settings/calendar_screen.dart';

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
  Future<void> _run() async {
    final l = context.l10n;
    final toasts = context.toasts;
    setState(() => _busy = true);
    try {
      final r = await ref
          .read(apiProvider)
          .eventToCalendar(widget.messageId, booking: widget.booking);
      final name = r.calendar;
      toasts.show(switch (r.result) {
        'added' => l.calendarAdded(name),
        'updated' => l.calendarUpdated(name),
        'removed' => l.calendarRemoved(name),
        'outdated' => l.calendarOutdated(name),
        'unsupported' => l.calendarUnsupported,
        'managed' => l.calendarManaged(name),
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
    return Align(
      alignment: AlignmentDirectional.centerStart,
      child: TextButton.icon(
        key: Key(n == null ? 'invite.calendar' : 'booking.$n.calendar'),
        style: TextButton.styleFrom(
          foregroundColor: widget.cancelled
              ? cs.onErrorContainer
              : cs.onSurface,
        ),
        onPressed: _busy ? null : _run,
        icon: Icon(
          widget.cancelled
              ? Icons.event_busy_outlined
              : Icons.event_available_outlined,
        ),
        label: Text(widget.cancelled ? l.calendarRemove : l.calendarAdd),
      ),
    );
  }
}
