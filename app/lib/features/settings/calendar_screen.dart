import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import 'dav_sign_in_dialog.dart';

final calendarProvider = FutureProvider.autoDispose<CalendarTarget?>(
  (ref) => ref.watch(apiProvider).calendar(),
);

/// Settings › Calendar: the CalDAV calendar events from mail go to.
class CalendarScreen extends ConsumerWidget {
  const CalendarScreen({super.key});

  Future<void> _connect(
    BuildContext context,
    WidgetRef ref, [
    CalendarTarget? target,
  ]) async {
    final l = context.l10n;
    final t = await showDialog<CalendarTarget>(
      context: context,
      barrierDismissible: false,
      builder: (_) => DavSignInDialog<CalendarTarget>(
        title: target == null ? l.calendarConnect : l.cardDavSignIn,
        url: target?.url,
        username: target?.username,
        connect: (api, url, username, password) =>
            api.connectCalendar(url, username, password),
      ),
    );
    if (t != null && context.mounted) ref.invalidate(calendarProvider);
  }

  Future<void> _run(
    BuildContext context,
    WidgetRef ref,
    Future<void> Function() change,
  ) async {
    final l = context.l10n;
    final toasts = context.toasts;
    try {
      await change();
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
    if (context.mounted) ref.invalidate(calendarProvider);
  }

  Future<void> _disconnect(
    BuildContext context,
    WidgetRef ref,
    CalendarTarget t,
  ) async {
    final l = context.l10n;
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(l.calendarDisconnectTitle(t.host)),
        content: Text(l.calendarDisconnectBody),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(false),
            child: Text(l.cancel),
          ),
          FilledButton(
            key: const Key('calendar.disconnect.confirm'),
            onPressed: () => Navigator.of(context).pop(true),
            child: Text(l.calendarDisconnect),
          ),
        ],
      ),
    );
    if (ok != true || !context.mounted) return;
    await _run(context, ref, ref.read(apiProvider).disconnectCalendar);
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final intro = Padding(
      padding: const EdgeInsets.all(16),
      child: Text(l.calendarIntro),
    );
    return Scaffold(
      appBar: AppBar(title: Text(l.calendarTitle)),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 640),
          child: ref
              .watch(calendarProvider)
              .when(
                loading: () => const Center(child: CircularProgressIndicator()),
                error: (e, _) => Center(child: Text(describeError(l, e))),
                data: (t) => ListView(
                  children: [
                    intro,
                    if (t == null)
                      Center(
                        child: FilledButton.icon(
                          key: const Key('calendar.connect'),
                          onPressed: () => _connect(context, ref),
                          icon: const Icon(Icons.add),
                          label: Text(l.calendarConnect),
                        ),
                      )
                    else ...[
                      ListTile(
                        leading: const Icon(Icons.cloud_done_outlined),
                        title: Text(t.host, overflow: TextOverflow.ellipsis),
                        subtitle: Text(
                          t.username,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                      Padding(
                        padding: const EdgeInsets.fromLTRB(16, 16, 16, 4),
                        child: Text(
                          l.calendarChoose,
                          style: Theme.of(context).textTheme.titleSmall,
                        ),
                      ),
                      RadioGroup<String>(
                        groupValue: t.calendar,
                        onChanged: (v) => v == null
                            ? null
                            : _run(
                                context,
                                ref,
                                () => ref.read(apiProvider).chooseCalendar(v),
                              ),
                        child: Column(
                          children: [
                            for (final c in t.calendars)
                              RadioListTile<String>(
                                key: Key('calendar.${c.name}'),
                                value: c.url,
                                title: Text(c.name),
                              ),
                          ],
                        ),
                      ),
                      Padding(
                        padding: const EdgeInsets.all(16),
                        child: Wrap(
                          spacing: 8,
                          children: [
                            TextButton(
                              key: const Key('calendar.signin'),
                              onPressed: () => _connect(context, ref, t),
                              child: Text(l.cardDavSignIn),
                            ),
                            TextButton(
                              key: const Key('calendar.disconnect'),
                              onPressed: () => _disconnect(context, ref, t),
                              child: Text(l.calendarDisconnect),
                            ),
                          ],
                        ),
                      ),
                    ],
                  ],
                ),
              ),
        ),
      ),
    );
  }
}
