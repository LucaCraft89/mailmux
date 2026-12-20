import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/motion/motion.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import 'mail_controllers.dart';
import 'mail_view.dart';

/// Hour the preset snooze times come back at, besides "later today".
const _morning = 8;

/// A preset snooze time.
typedef SnoozeChoice = ({String key, DateTime at});

/// The preset times offered at [now]: later today (while the day lasts),
/// tomorrow morning, the weekend (on weekdays before Friday evening) and
/// next Monday morning.
List<SnoozeChoice> snoozeChoices(DateTime now) {
  DateTime day(int addDays, [int hour = _morning]) =>
      DateTime(now.year, now.month, now.day + addDays, hour);
  final later = DateTime(now.year, now.month, now.day, now.hour + 3);
  final toSaturday = (DateTime.saturday - now.weekday) % 7;
  final toMonday = (DateTime.monday - now.weekday + 7) % 7;
  return [
    if (later.day == now.day && later.hour <= 21) (key: 'later', at: later),
    (key: 'tomorrow', at: day(1)),
    if (now.weekday < DateTime.saturday &&
        !(now.weekday == DateTime.friday && now.hour >= 17))
      (key: 'weekend', at: day(toSaturday)),
    (key: 'nextWeek', at: day(toMonday == 0 ? 7 : toMonday)),
  ];
}

/// "Tue 8:00", or with the date when it is not within the week.
String formatSnooze(DateTime at, {required String locale, DateTime? now}) {
  final n = now ?? DateTime.now();
  final time = DateFormat.Hm(locale).format(at);
  final days = DateTime(
    at.year,
    at.month,
    at.day,
  ).difference(DateTime(n.year, n.month, n.day)).inDays;
  if (days >= 0 && days < 7) {
    return '${DateFormat.E(locale).format(at)} $time';
  }
  return '${DateFormat.MMMd(locale).format(at)} $time';
}

/// Asks when the threads should come back. Null when cancelled.
Future<DateTime?> pickSnoozeTime(BuildContext context) async {
  final l = context.l10n;
  final locale = Localizations.localeOf(context).toLanguageTag();
  final now = DateTime.now();
  final picked = await showDialog<Object>(
    context: context,
    builder: (ctx) => SimpleDialog(
      key: const Key('snooze.dialog'),
      title: Text(l.snoozeTitle),
      children: [
        for (final c in snoozeChoices(now))
          ListTile(
            key: Key('snooze.${c.key}'),
            leading: Icon(switch (c.key) {
              'later' => Icons.schedule,
              'tomorrow' => Icons.wb_sunny_outlined,
              'weekend' => Icons.weekend_outlined,
              _ => Icons.date_range_outlined,
            }),
            title: Text(switch (c.key) {
              'later' => l.snoozeLaterToday,
              'tomorrow' => l.snoozeTomorrow,
              'weekend' => l.snoozeWeekend,
              _ => l.snoozeNextWeek,
            }),
            trailing: Text(formatSnooze(c.at, locale: locale, now: now)),
            onTap: () => Navigator.of(ctx).pop(c.at),
          ),
        const Divider(),
        ListTile(
          key: const Key('snooze.pick'),
          leading: const Icon(Icons.edit_calendar_outlined),
          title: Text(l.snoozePick),
          onTap: () => Navigator.of(ctx).pop(#pick),
        ),
      ],
    ),
  );
  if (picked is DateTime) return picked;
  if (picked != #pick || !context.mounted) return null;
  final date = await showDatePicker(
    context: context,
    initialDate: now.add(const Duration(days: 1)),
    firstDate: DateTime(now.year, now.month, now.day),
    lastDate: now.add(const Duration(days: 3650)),
  );
  if (date == null || !context.mounted) return null;
  final time = await showTimePicker(
    context: context,
    initialTime: const TimeOfDay(hour: _morning, minute: 0),
  );
  if (time == null) return null;
  final at = DateTime(date.year, date.month, date.day, time.hour, time.minute);
  return at.isAfter(DateTime.now()) ? at : null;
}

/// Whether "Snooze" is offered in [view].
bool snoozeApplies(MailView view) => switch (view.folder) {
  Folder.trash || Folder.spam || Folder.drafts || Folder.sent => false,
  _ => true,
};

/// "Snooze" (or, in the Snoozed view, "Unsnooze" too) for [threadIds].
List<Widget> snoozeButtons(
  BuildContext context,
  WidgetRef ref, {
  required MailView view,
  required List<String> threadIds,
  String keyPrefix = 'action',
  VoidCallback? onDone,
}) {
  if (!snoozeApplies(view)) return const [];
  final l = context.l10n;
  return [
    if (view.folder == Folder.snoozed)
      MotionIconButton(
        key: Key('$keyPrefix.unsnooze'),
        tooltip: l.actionUnsnooze,
        icon: Icons.alarm_off,
        onPressed: () {
          onDone?.call();
          runSnooze(context, ref, threadIds: threadIds, until: null);
        },
      ),
    MotionIconButton(
      key: Key('$keyPrefix.snooze'),
      tooltip: l.actionSnooze,
      icon: Icons.snooze,
      onPressed: () =>
          snoozeWithPicker(context, ref, threadIds: threadIds, onDone: onDone),
    ),
  ];
}

/// Asks for a time, then snoozes.
Future<void> snoozeWithPicker(
  BuildContext context,
  WidgetRef ref, {
  required List<String> threadIds,
  VoidCallback? onDone,
}) async {
  if (threadIds.isEmpty) return;
  final until = await pickSnoozeTime(context);
  if (until == null || !context.mounted) return;
  onDone?.call();
  await runSnooze(context, ref, threadIds: threadIds, until: until);
}

/// Snoozes [threadIds] until [until], or brings them back (null). Drops
/// them from the list at once and offers Undo.
Future<void> runSnooze(
  BuildContext context,
  WidgetRef ref, {
  required List<String> threadIds,
  required DateTime? until,
}) async {
  if (threadIds.isEmpty) return;
  final container = ProviderScope.containerOf(context, listen: false);
  final toasts = context.toasts;
  final l = context.l10n;
  final locale = Localizations.localeOf(context).toLanguageTag();
  final view = container.read(selectedViewProvider);
  final list = container.read(threadListProvider(view).notifier);
  final api = container.read(apiProvider);
  final ids = threadIds.toSet();
  // What Undo goes back to: the snooze times shown in the list.
  final before = {
    for (final t in container.read(threadListProvider(view)).items)
      if (ids.contains(t.id)) t.id: t.snoozedUntil,
  };

  container.read(threadSelectionProvider.notifier).clear();
  if (ids.contains(container.read(selectedThreadProvider))) {
    container.read(selectedThreadProvider.notifier).select(null);
  }
  final hides =
      (until != null && view.folder == Folder.inbox) ||
      (until == null && view.folder == Folder.snoozed);
  if (hides) list.removeLocally(ids);

  const key = Key('thread.action');
  final n = threadIds.length;
  try {
    await api.snoozeThreads(threadIds, until);
  } on ApiException catch (e) {
    if (e is UnauthorizedException) {
      await container.read(sessionProvider.notifier).expire();
      return;
    }
    await list.refresh();
    toasts.error(describeError(l, e), key: key);
    return;
  }
  if (!hides) await list.refresh();
  toasts.show(
    until == null
        ? l.threadsUnsnoozed(n)
        : l.threadsSnoozed(n, formatSnooze(until, locale: locale)),
    key: key,
    icon: until == null ? Icons.alarm_off : Icons.snooze,
    action: ToastAction(l.undo, key: const Key('thread.undo'), () async {
      try {
        // Group by the previous time so each thread gets its own back.
        final byTime = <DateTime?, List<String>>{};
        for (final id in threadIds) {
          final prev = before[id];
          final keep = prev != null && prev.isAfter(DateTime.now());
          (byTime[keep ? prev : null] ??= []).add(id);
        }
        for (final e in byTime.entries) {
          await api.snoozeThreads(e.value, e.key);
        }
        await list.refresh();
      } on ApiException catch (e) {
        toasts.error(describeError(l, e), key: key);
      }
    }),
  );
}
