import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/widgets/banner_colors.dart';
import '../../core/api/api_client.dart';
import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/motion/motion.dart';
import '../../core/prefs/ui_prefs.dart';
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../auth/session_controller.dart';
import '../live/live_events.dart';
import '../mail/mail_controllers.dart';
import '../mail/mail_view.dart';
import 'compose_draft.dart';
import 'compose_screen.dart';
import 'send_toasts.dart';
import '../../core/widgets/loading.dart';

// ---- Undo-send delay ----

const undoSendChoices = [0, 5, 10, 20, 30];

final undoSendSecsProvider = NotifierProvider<UndoSendController, int>(
  UndoSendController.new,
);

/// Seconds a sent message waits in the outbox so it can be taken back.
/// Synced across the user's clients (`sending.undo_secs`).
class UndoSendController extends Notifier<int> {
  static const _path = ['sending', 'undo_secs'];
  static const defaultSecs = 10;

  static int of(UiPrefs p) {
    final v = p.at(_path);
    return v is int && undoSendChoices.contains(v) ? v : defaultSecs;
  }

  @override
  int build() => ref.watch(uiPrefsProvider.select(of));

  Future<void> set(int secs) async {
    state = secs;
    await ref.read(uiPrefsProvider.notifier).set(_path, secs);
  }
}

class UndoSendPanel extends ConsumerWidget {
  const UndoSendPanel({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final secs = ref.watch(undoSendSecsProvider);
    return ListTile(
      leading: const Icon(Icons.undo),
      title: Text(l.undoSend),
      subtitle: Text(l.undoSendHint),
      trailing: DropdownButton<int>(
        key: const Key('settings.undoSend'),
        value: secs,
        underline: const SizedBox.shrink(),
        onChanged: (v) {
          if (v != null) ref.read(undoSendSecsProvider.notifier).set(v);
        },
        items: [
          for (final s in undoSendChoices)
            DropdownMenuItem(
              value: s,
              child: Text(s == 0 ? l.off : l.secondsShort(s)),
            ),
        ],
      ),
    );
  }
}

// ---- Outbox list ----

final outboxProvider =
    AsyncNotifierProvider.autoDispose<OutboxController, List<OutboxItem>>(
      OutboxController.new,
    );

/// Queued messages. Refreshes on live events and shortly after the next
/// item is due, so delivered ones drop off without a manual refresh.
class OutboxController extends AsyncNotifier<List<OutboxItem>> {
  Timer? _timer;

  @override
  Future<List<OutboxItem>> build() async {
    ref.listen(liveEventsProvider.select((s) => s.revision), (_, _) {
      refresh();
    });
    ref.onDispose(() => _timer?.cancel());
    final items = await ref.watch(apiProvider).outbox();
    _schedule(items);
    return items;
  }

  void _schedule(List<OutboxItem> items) {
    _timer?.cancel();
    if (items.isEmpty) return;
    final now = DateTime.now();
    var wait = const Duration(minutes: 1);
    for (final i in items) {
      final at = i.sendAt;
      if (at == null || i.status == OutboxStatus.failed) continue;
      final d = at.difference(now) + const Duration(seconds: 3);
      if (d < wait) wait = d;
    }
    if (wait < const Duration(seconds: 2)) wait = const Duration(seconds: 2);
    _timer = Timer(wait, refresh);
  }

  Future<void> refresh() async {
    try {
      final items = await ref.read(apiProvider).outbox();
      _schedule(items);
      state = AsyncData(items);
    } on ApiException catch (e, st) {
      if (!state.hasValue) state = AsyncError(e, st);
    }
  }

  void removeLocally(String id) {
    final items = state.value;
    if (items == null) return;
    state = AsyncData([...items.where((i) => i.id != id)]);
  }
}

ComposeDraft draftFromRequest(SendRequest r) => ComposeDraft.fromRequest(r);

/// Takes a queued message back and reopens it with [reopen] (see
/// [composeOpener]), which works after the composer that sent it closed.
Future<void> takeBackAndEdit(
  MailmuxApi api,
  String outboxId, {
  required ComposeOpener reopen,
  required ToastController toasts,
  required AppLocalizations l,
}) async {
  try {
    final req = await api.takeFromOutbox(outboxId);
    await reopen(draftFromRequest(req));
  } on ConflictException {
    toasts.show(l.alreadySending);
  } on NotFoundException {
    toasts.show(l.alreadySent);
  } on ApiException catch (e) {
    toasts.error(describeError(l, e));
  }
}

// ---- Banner ----

/// Failed messages the user put off in this session.
final _putOffProvider = NotifierProvider<_PutOff, Set<String>>(_PutOff.new);

class _PutOff extends Notifier<Set<String>> {
  @override
  Set<String> build() => const {};
  void add(Iterable<String> ids) => state = {...state, ...ids};
}

/// "A message was not sent" above the panes: it may have failed while no app
/// was open.
class UnsentBanner extends ConsumerWidget {
  const UnsentBanner({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final putOff = ref.watch(_putOffProvider);
    final failed = [
      for (final i in ref.watch(outboxProvider).value ?? const <OutboxItem>[])
        if (i.status == OutboxStatus.failed && !putOff.contains(i.id)) i,
    ];
    MaterialBanner? banner;
    if (failed.isNotEmpty) {
      final subject = failed.first.subject;
      banner = MaterialBanner(
        key: const Key('banner.unsent'),
        backgroundColor: cs.errorContainer,
        leading: Icon(Icons.error_outline, color: cs.onErrorContainer),
        content: Text(
          failed.length > 1
              ? l.unsentMany(failed.length)
              : l.unsentOne(subject.isEmpty ? l.noSubject : subject),
          maxLines: 3,
          overflow: TextOverflow.ellipsis,
          style: TextStyle(color: cs.onErrorContainer),
        ),
        actions: [
          TextButton(
            onPressed: () =>
                ref.read(_putOffProvider.notifier).add(failed.map((i) => i.id)),
            child: Text(l.later),
          ),
          FilledButton.tonal(
            key: const Key('banner.unsent.open'),
            onPressed: () => Navigator.of(context).push(
              MaterialPageRoute<void>(builder: (_) => const OutboxScreen()),
            ),
            child: Text(l.unsentOpen),
          ),
        ],
      );
    }
    return AnimatedSize(
      duration: const Duration(milliseconds: 250),
      child: banner == null
          ? const SizedBox(width: double.infinity)
          : BannerColors(banner: banner),
    );
  }
}

// ---- Outbox screen ----

class OutboxScreen extends ConsumerWidget {
  const OutboxScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final outbox = ref.watch(outboxProvider);
    final accounts = {
      for (final a in ref.watch(accountsProvider).value ?? const <Account>[])
        a.id: a,
    };
    final locale = Localizations.localeOf(context).toLanguageTag();
    return Scaffold(
      appBar: AppBar(title: Text(l.outbox)),
      body: outbox.when(
        loading: () => const Loading(),
        error: (e, _) =>
            Center(child: Text(e is ApiException ? describeError(l, e) : '$e')),
        data: (items) => items.isEmpty
            ? Center(child: Text(l.outboxEmpty, key: const Key('outbox.empty')))
            : ListView.separated(
                padding: const EdgeInsets.symmetric(vertical: 8),
                itemCount: items.length,
                separatorBuilder: (_, _) => const Divider(height: 1),
                itemBuilder: (context, i) => _OutboxTile(
                  item: items[i],
                  account: accounts[items[i].accountId],
                  locale: locale,
                ),
              ),
      ),
    );
  }
}

class _OutboxTile extends ConsumerWidget {
  const _OutboxTile({
    required this.item,
    required this.account,
    required this.locale,
  });
  final OutboxItem item;
  final Account? account;
  final String locale;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final theme = Theme.of(context);
    final status = switch (item.status) {
      OutboxStatus.sending => l.outboxSending,
      OutboxStatus.failed => notSent(l, item.lastError),
      OutboxStatus.pending when item.lastError != null => l.outboxRetrying(
        sendError(l, item.lastError),
      ),
      OutboxStatus.pending => l.scheduledFor(
        formatFullDate(item.sendAt, locale: locale),
      ),
    };
    final problem =
        item.status == OutboxStatus.failed || item.lastError != null;
    final busy = item.status == OutboxStatus.sending;

    Future<void> act(Future<void> Function(MailmuxApi api) f) async {
      final toasts = context.toasts;
      try {
        await f(ref.read(apiProvider));
      } on ConflictException {
        toasts.show(l.alreadySending);
      } on NotFoundException {
        toasts.show(l.alreadySent);
      } on ApiException catch (e) {
        toasts.error(describeError(l, e));
      }
      await ref.read(outboxProvider.notifier).refresh();
    }

    final buttons = busy
        ? const SizedBox.square(
            dimension: 20,
            child: CircularProgressIndicator(strokeWidth: 2),
          )
        : Wrap(
            alignment: WrapAlignment.end,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              if (mayBeSent(item.lastError))
                TextButton(
                  key: Key('outbox.${item.id}.look'),
                  onPressed: () {
                    ref.read(selectedThreadProvider.notifier).select(null);
                    ref
                        .read(selectedViewProvider.notifier)
                        .selectFolder(Folder.sent);
                    Navigator.of(context).popUntil((r) => r.isFirst);
                  },
                  child: Text(l.openSent),
                ),
              MotionIconButton(
                key: Key('outbox.${item.id}.send'),
                tooltip: l.sendNow,
                icon: Icons.send_outlined,
                onPressed: () => act((api) => api.sendOutboxNow(item.id)),
              ),
              MotionIconButton(
                key: Key('outbox.${item.id}.edit'),
                tooltip: l.edit,
                icon: Icons.edit_outlined,
                onPressed: () =>
                    takeBackAndEdit(
                      ref.read(apiProvider),
                      item.id,
                      reopen: composeOpener(context),
                      toasts: context.toasts,
                      l: l,
                    ).whenComplete(
                      () => ref.read(outboxProvider.notifier).refresh(),
                    ),
              ),
              MotionIconButton(
                key: Key('outbox.${item.id}.delete'),
                tooltip: l.delete,
                icon: Icons.delete_outline,
                onPressed: () async {
                  final ok = await showDialog<bool>(
                    context: context,
                    builder: (c) => AlertDialog(
                      content: Text(l.deleteQueuedConfirm),
                      actions: [
                        TextButton(
                          onPressed: () => Navigator.pop(c, false),
                          child: Text(l.cancel),
                        ),
                        FilledButton(
                          key: const Key('outbox.confirmDelete'),
                          onPressed: () => Navigator.pop(c, true),
                          child: Text(l.delete),
                        ),
                      ],
                    ),
                  );
                  if (ok != true) return;
                  ref.read(outboxProvider.notifier).removeLocally(item.id);
                  await act((api) async => api.takeFromOutbox(item.id));
                },
              ),
            ],
          );
    final note = problem ? TextStyle(color: theme.colorScheme.error) : null;
    return LayoutBuilder(
      key: Key('outbox.${item.id}'),
      builder: (context, box) {
        // On a phone the buttons would leave no room for what went wrong.
        final narrow = box.maxWidth < 600;
        return ListTile(
          titleAlignment: ListTileTitleAlignment.top,
          leading: Icon(
            problem ? Icons.error_outline : Icons.schedule_send_outlined,
            color: problem ? theme.colorScheme.error : account?.let(Color.new),
          ),
          title: Text(
            item.subject.isEmpty ? l.noSubject : item.subject,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
          subtitle: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                item.to.join(', '),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
              Text(
                status,
                maxLines: 8,
                overflow: TextOverflow.ellipsis,
                style: note,
              ),
              if (narrow)
                Padding(
                  padding: const EdgeInsets.only(top: 4),
                  child: Align(
                    alignment: AlignmentDirectional.centerEnd,
                    child: buttons,
                  ),
                ),
            ],
          ),
          trailing: narrow ? null : buttons,
        );
      },
    );
  }
}

extension on Account {
  T let<T>(T Function(int) f) => f(colorValue);
}

// ---- Schedule picker ----

/// Preset send times: tomorrow 8:00 and 13:00, next Monday 8:00.
List<DateTime> schedulePresets(DateTime now) {
  var monday = DateTime(now.year, now.month, now.day + 1);
  while (monday.weekday != DateTime.monday) {
    monday = DateTime(monday.year, monday.month, monday.day + 1);
  }
  // By the clock, also when it changes that night.
  return [
    DateTime(now.year, now.month, now.day + 1, 8),
    DateTime(now.year, now.month, now.day + 1, 13),
    DateTime(monday.year, monday.month, monday.day, 8),
  ];
}

Future<DateTime?> pickScheduleTime(BuildContext context) async {
  final l = context.l10n;
  final locale = Localizations.localeOf(context).toLanguageTag();
  final presets = schedulePresets(DateTime.now());
  final labels = [l.tomorrowMorning, l.tomorrowAfternoon, l.nextMondayMorning];
  final picked = await showDialog<Object>(
    context: context,
    builder: (c) => SimpleDialog(
      title: Text(l.scheduleSend),
      children: [
        for (var i = 0; i < presets.length; i++)
          ListTile(
            key: Key('schedule.preset$i'),
            leading: const Icon(Icons.schedule_outlined),
            title: Text(labels[i]),
            subtitle: Text(formatFullDate(presets[i], locale: locale)),
            onTap: () => Navigator.pop(c, presets[i]),
          ),
        const Divider(),
        ListTile(
          key: const Key('schedule.custom'),
          leading: const Icon(Icons.edit_calendar_outlined),
          title: Text(l.pickDateTime),
          onTap: () => Navigator.pop(c, 'custom'),
        ),
      ],
    ),
  );
  if (picked is DateTime) return picked;
  if (picked != 'custom' || !context.mounted) return null;
  final now = DateTime.now();
  final date = await showDatePicker(
    context: context,
    firstDate: DateTime(now.year, now.month, now.day),
    lastDate: now.add(const Duration(days: 365)),
    initialDate: now,
  );
  if (date == null || !context.mounted) return null;
  final time = await showTimePicker(
    context: context,
    initialTime: TimeOfDay.fromDateTime(now.add(const Duration(hours: 1))),
  );
  if (time == null) return null;
  return DateTime(date.year, date.month, date.day, time.hour, time.minute);
}
