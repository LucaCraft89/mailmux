import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../../core/widgets/page_column.dart';
import 'dav_sign_in_dialog.dart';
import '../../core/widgets/loading.dart';

final calendarProvider = FutureProvider.autoDispose<CalendarTarget?>(
  (ref) => ref.watch(apiProvider).calendar(),
);

/// Whether the admin has set up signing in there.
final _signInProvider = FutureProvider.autoDispose.family<bool, OAuthIdp>(
  (ref, idp) => ref.watch(apiProvider).oauthConfigured(idp),
);

/// Opens [CalendarScreen], and says which calendar is connected.
class CalendarTile extends ConsumerWidget {
  const CalendarTile({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final t = ref.watch(calendarProvider).value;
    return Card.outlined(
      clipBehavior: Clip.antiAlias,
      child: ListTile(
        leading: const Icon(Icons.calendar_month_outlined),
        title: Text(l.calendarTitle),
        subtitle: Text(
          t == null ? l.calendarHint : '${t.host} · ${t.username}',
        ),
        trailing: const Icon(Icons.chevron_right),
        onTap: () async {
          await Navigator.of(context).push(
            MaterialPageRoute<void>(builder: (_) => const CalendarScreen()),
          );
          if (context.mounted) ref.invalidate(calendarProvider);
        },
      ),
    );
  }
}

/// Settings › Calendar, and Manage accounts: the calendar events from mail go to.
class CalendarScreen extends ConsumerStatefulWidget {
  const CalendarScreen({super.key});

  @override
  ConsumerState<CalendarScreen> createState() => _CalendarScreenState();
}

class _CalendarScreenState extends ConsumerState<CalendarScreen> {
  /// Back from the sign-in page in the browser.
  late final _back = AppLifecycleListener(
    onResume: () => ref.invalidate(calendarProvider),
  );

  @override
  void initState() {
    super.initState();
    _back;
  }

  @override
  void dispose() {
    _back.dispose();
    super.dispose();
  }

  Future<void> _signIn(
    BuildContext context,
    OAuthIdp idp, [
    CalendarTarget? target,
  ]) async {
    final l = context.l10n;
    final toasts = context.toasts;
    try {
      final url = await ref
          .read(apiProvider)
          .startCalendarSignIn(idp, loginHint: target?.username);
      if (await launchUrl(url, mode: LaunchMode.externalApplication)) {
        toasts.show(
          l.calendarGoogleContinue,
          icon: Icons.open_in_browser,
          duration: const Duration(seconds: 8),
        );
      } else {
        toasts.error(l.errorUnexpected);
      }
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
  }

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
  Widget build(BuildContext context) {
    final l = context.l10n;
    final intro = Padding(
      padding: const EdgeInsets.all(16),
      child: Text(l.calendarIntro),
    );
    return Scaffold(
      appBar: AppBar(title: Text(l.calendarTitle)),
      body: PageColumn(
        maxWidth: 640,
        child: ref
            .watch(calendarProvider)
            .when(
              loading: () => const Loading(),
              error: (e, _) => Center(child: Text(describeError(l, e))),
              data: (t) => ListView(
                children: [
                  intro,
                  if (t == null)
                    Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 16),
                      child: Wrap(
                        alignment: WrapAlignment.center,
                        spacing: 8,
                        runSpacing: 8,
                        children: [
                          for (final (idp, name) in const [
                            (OAuthIdp.google, 'Google Calendar'),
                            (OAuthIdp.microsoft, 'Outlook'),
                          ])
                            if (ref.watch(_signInProvider(idp)).value ?? false)
                              FilledButton.icon(
                                key: Key('calendar.${idp.name}'),
                                onPressed: () => _signIn(context, idp),
                                icon: const Icon(Icons.open_in_browser),
                                label: Text(name),
                              ),
                          FilledButton.tonalIcon(
                            key: const Key('calendar.connect'),
                            onPressed: () => _connect(context, ref),
                            icon: const Icon(Icons.dns_outlined),
                            label: Text(l.calendarConnect),
                          ),
                        ],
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
                    const SizedBox(height: 8),
                    SwitchListTile(
                      key: const Key('calendar.auto'),
                      title: Text(l.calendarAuto),
                      subtitle: Text(l.calendarAutoHint),
                      value: t.auto,
                      onChanged: (v) => _run(
                        context,
                        ref,
                        () => ref.read(apiProvider).setCalendarAuto(v),
                      ),
                    ),
                    if (t.error case final code? when t.auto)
                      ListTile(
                        key: const Key('calendar.error'),
                        leading: Icon(
                          Icons.error_outline,
                          color: Theme.of(context).colorScheme.error,
                        ),
                        title: Text(l.calendarAutoFailed),
                        subtitle: Text(
                          describeError(l, BadRequestException(code)),
                        ),
                      ),
                    Padding(
                      padding: const EdgeInsets.all(16),
                      child: Wrap(
                        spacing: 8,
                        children: [
                          TextButton(
                            key: const Key('calendar.signin'),
                            onPressed: () => switch (t.idp) {
                              final idp? => _signIn(context, idp, t),
                              null => _connect(context, ref, t),
                            },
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
    );
  }
}
