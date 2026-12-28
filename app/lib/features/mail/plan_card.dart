import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../settings/calendar_screen.dart';
import 'calendar_button.dart';
import '../theme/theme_settings.dart';

/// A meeting the text of a message talks about, offered for the calendar.
class PlanCard extends ConsumerWidget {
  const PlanCard({
    super.key,
    required this.plan,
    required this.index,
    required this.messageId,
    required this.subject,
  });
  final Plan plan;
  final int index;
  final String messageId;
  final String subject;

  /// Over already: nothing to add.
  static bool isPast(Plan p) {
    final d = p.date;
    if (d == null) return false;
    return d.isBefore(DateUtils.dateOnly(DateTime.now()));
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final locale = Localizations.localeOf(context).toString();
    final known = [
      if (plan.date case final d?) DateFormat.yMMMEd(locale).format(d),
      if (plan.time case final t?) _hour(context, t),
      ?plan.place,
    ].join(', ');
    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: Material(
        key: Key('plan.$index'),
        color: cs.surfaceContainerHigh,
        borderRadius: Corners.of(context, 12),
        child: ListTile(
          leading: const Icon(Icons.event_outlined),
          title: Text('“${plan.text}”', style: const TextStyle(fontSize: 14)),
          subtitle: known.isEmpty ? null : Text(known),
          trailing: IconButton.filledTonal(
            key: Key('plan.$index.add'),
            tooltip: l.calendarAdd,
            icon: const Icon(Icons.add),
            onPressed: () => showDialog<void>(
              context: context,
              builder: (_) => _PlanDialog(
                plan: plan,
                index: index,
                messageId: messageId,
                subject: subject,
              ),
            ),
          ),
        ),
      ),
    );
  }
}

String _hour(BuildContext context, Duration t) =>
    DateFormat.Hm(Localizations.localeOf(context).toString())
        .format(DateTime(2000).add(t));

class _PlanDialog extends ConsumerStatefulWidget {
  const _PlanDialog({
    required this.plan,
    required this.index,
    required this.messageId,
    required this.subject,
  });
  final Plan plan;
  final int index;
  final String messageId;
  final String subject;

  @override
  ConsumerState<_PlanDialog> createState() => _PlanDialogState();
}

class _PlanDialogState extends ConsumerState<_PlanDialog> {
  late final _title = TextEditingController(
    text: widget.plan.title ?? widget.subject,
  );
  late final _place = TextEditingController(text: widget.plan.place);
  late DateTime? _date = widget.plan.date;

  /// Null: all day.
  late Duration? _start = widget.plan.time;
  late Duration? _end = widget.plan.end ?? _hourAfter(widget.plan.time);
  bool _busy = false;

  /// Null: the usual one.
  (CalendarChoice, String)? _to;

  static Duration? _hourAfter(Duration? t) =>
      t == null ? null : t + const Duration(hours: 1);

  @override
  void dispose() {
    _title.dispose();
    _place.dispose();
    super.dispose();
  }

  Future<void> _pickDate() async {
    final now = DateTime.now();
    final d = await showDatePicker(
      context: context,
      initialDate: _date ?? now,
      firstDate: DateTime(now.year - 1),
      lastDate: DateTime(now.year + 5),
    );
    if (d != null && mounted) setState(() => _date = d);
  }

  Future<Duration?> _pickTime(Duration? from) async {
    final t = await showTimePicker(
      context: context,
      initialTime: from == null
          ? const TimeOfDay(hour: 12, minute: 0)
          : TimeOfDay(hour: from.inHours % 24, minute: from.inMinutes % 60),
    );
    return t == null ? null : Duration(hours: t.hour, minutes: t.minute);
  }

  Future<void> _pickStart() async {
    final t = await _pickTime(_start);
    if (t == null || !mounted) return;
    setState(() {
      // The length stays as it was.
      final length = (_end ?? Duration.zero) - (_start ?? Duration.zero);
      _end = t + (_start == null ? const Duration(hours: 1) : length);
      _start = t;
    });
  }

  Future<void> _pickEnd() async {
    final t = await _pickTime(_end);
    if (t == null || !mounted) return;
    // Before the start means after midnight.
    setState(() => _end = t > _start! ? t : t + const Duration(days: 1));
  }

  Future<void> _save() async {
    final l = context.l10n;
    final toasts = context.toasts;
    final navigator = Navigator.of(context);
    final day = _date!;
    // By the clock, also on days that change to summer time.
    DateTime at(Duration t) =>
        DateTime(day.year, day.month, day.day, 0, t.inMinutes);
    setState(() => _busy = true);
    try {
      final r = await ref
          .read(apiProvider)
          .planToCalendar(
            widget.messageId,
            widget.index,
            title: _title.text.trim(),
            start: _start == null ? day : at(_start!),
            end: _start == null ? day : at(_end!),
            allDay: _start == null,
            location: _place.text.trim(),
            to: _to?.$1,
          );
      navigator.pop();
      toasts.show(calendarToast(l, r));
    } on ApiException catch (e) {
      if (e.message == 'no_calendar') {
        await navigator.push(
          MaterialPageRoute<void>(builder: (_) => const CalendarScreen()),
        );
      } else {
        toasts.error(describeError(l, e));
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final locale = Localizations.localeOf(context).toString();
    final start = _start;
    return AlertDialog(
      title: Text(l.calendarAdd),
      scrollable: true,
      content: SizedBox(
        width: 400,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              '“${widget.plan.text}”',
              style: Theme.of(context).textTheme.bodySmall,
            ),
            const SizedBox(height: 16),
            TextField(
              key: const Key('plan.title'),
              controller: _title,
              decoration: InputDecoration(labelText: l.planTitle),
              onChanged: (_) => setState(() {}),
            ),
            const SizedBox(height: 12),
            TextField(
              key: const Key('plan.place'),
              controller: _place,
              decoration: InputDecoration(labelText: l.planPlace),
            ),
            const SizedBox(height: 12),
            OutlinedButton.icon(
              key: const Key('plan.date'),
              onPressed: _pickDate,
              icon: const Icon(Icons.calendar_today_outlined, size: 18),
              label: Text(
                _date == null
                    ? l.planChooseDay
                    : DateFormat.yMMMEd(locale).format(_date!),
              ),
            ),
            SwitchListTile(
              key: const Key('plan.allday'),
              contentPadding: EdgeInsets.zero,
              title: Text(l.planAllDay),
              value: start == null,
              onChanged: (v) async {
                if (!v) return _pickStart();
                setState(() => _start = _end = null);
              },
            ),
            if (start != null)
              Row(
                children: [
                  Expanded(
                    child: OutlinedButton(
                      key: const Key('plan.start'),
                      onPressed: _pickStart,
                      child: Text(_hour(context, start)),
                    ),
                  ),
                  const Padding(
                    padding: EdgeInsets.symmetric(horizontal: 8),
                    child: Text('–'),
                  ),
                  Expanded(
                    child: OutlinedButton(
                      key: const Key('plan.end'),
                      onPressed: _pickEnd,
                      child: Text(_hour(context, _end!)),
                    ),
                  ),
                ],
              ),
          ],
        ),
      ),
      actions: [
        CalendarMenu(
          key: const Key('plan.calendars'),
          onChosen: (to, name) => setState(() => _to = (to, name)),
        ),
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('plan.save'),
          onPressed: _busy || _date == null || _title.text.trim().isEmpty
              ? null
              : _save,
          child: Text(
            _to == null ? l.planAdd : l.calendarAddTo(_to!.$2),
            overflow: TextOverflow.ellipsis,
          ),
        ),
      ],
    );
  }
}
