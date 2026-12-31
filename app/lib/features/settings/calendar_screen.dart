import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../accounts/address_picker.dart';
import '../auth/session_controller.dart';
import '../../core/widgets/page_column.dart';
import 'dav_sign_in_dialog.dart';
import '../../core/widgets/loading.dart';

/// The calendar accounts, the main one first.
final calendarsProvider = FutureProvider.autoDispose<List<CalendarTarget>>(
  (ref) => ref.watch(apiProvider).calendars(),
);

/// Whether the admin has set up signing in there.
final _signInProvider = FutureProvider.autoDispose.family<bool, OAuthIdp>(
  (ref, idp) => ref.watch(apiProvider).oauthConfigured(idp),
);

/// Opens [CalendarScreen], and says which calendars are connected.
class CalendarTile extends ConsumerWidget {
  const CalendarTile({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final all = ref.watch(calendarsProvider).value ?? const [];
    return Card.outlined(
      clipBehavior: Clip.antiAlias,
      child: ListTile(
        leading: const Icon(Icons.calendar_month_outlined),
        title: Text(l.calendarTitle),
        subtitle: Text(
          all.isEmpty
              ? l.calendarHint
              : all.map((t) => '${t.host} · ${t.username}').join('\n'),
        ),
        trailing: const Icon(Icons.chevron_right),
        onTap: () async {
          await Navigator.of(context).push(
            MaterialPageRoute<void>(builder: (_) => const CalendarScreen()),
          );
          if (context.mounted) ref.invalidate(calendarsProvider);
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
    onResume: () => ref.invalidate(calendarsProvider),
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
    if (t != null && context.mounted) ref.invalidate(calendarsProvider);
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
    if (context.mounted) ref.invalidate(calendarsProvider);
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
    await _run(context, ref, () => ref.read(apiProvider).disconnectCalendar(t));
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
            .watch(calendarsProvider)
            .when(
              loading: () => const Loading(),
              error: (e, _) => Center(child: Text(describeError(l, e))),
              data: (all) => ListView(
                padding: const EdgeInsets.only(bottom: 24),
                children: [
                  intro,
                  for (final (n, t) in all.indexed)
                    _account(context, t, main: n == 0, several: all.length > 1),
                  if (all.isNotEmpty)
                    Padding(
                      padding: const EdgeInsets.fromLTRB(16, 16, 16, 8),
                      child: Text(
                        l.calendarAnother,
                        style: Theme.of(context).textTheme.titleSmall,
                      ),
                    ),
                  Padding(
                    padding: const EdgeInsets.symmetric(horizontal: 16),
                    child: Wrap(
                      alignment: all.isEmpty
                          ? WrapAlignment.center
                          : WrapAlignment.start,
                      spacing: 8,
                      runSpacing: 8,
                      children: [
                        for (final (idp, name) in const [
                          (OAuthIdp.google, 'Google Calendar'),
                          (OAuthIdp.microsoft, 'Outlook'),
                        ])
                          if (ref.watch(_signInProvider(idp)).value ?? false)
                            FilledButton.tonalIcon(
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
                  ),
                ],
              ),
            ),
      ),
    );
  }

  Widget _account(
    BuildContext context,
    CalendarTarget t, {
    required bool main,
    required bool several,
  }) {
    final l = context.l10n;
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final failed = t.auto ? t.error : null;
    final chosen = t.calendars
        .where((c) => c.url == t.calendar)
        .map((c) => c.name)
        .join();
    void change({
      String? calendar,
      bool? auto,
      List<String>? accounts,
      List<GroupAddress>? addresses,
      bool main = false,
    }) => _run(
      context,
      ref,
      () => ref
          .read(apiProvider)
          .changeCalendar(
            t,
            calendar: calendar,
            auto: auto,
            accounts: accounts,
            addresses: addresses,
            main: main,
          ),
    );
    Widget heading(String s) => Padding(
      padding: const EdgeInsets.fromLTRB(16, 12, 16, 4),
      child: Text(s, style: theme.textTheme.titleSmall),
    );
    final accounts = ref.watch(accountsProvider).value ?? const [];
    return Card.outlined(
      key: Key('calendar.account.${t.username}'),
      margin: const EdgeInsets.fromLTRB(16, 0, 16, 12),
      clipBehavior: Clip.antiAlias,
      child: ExpansionTile(
        key: PageStorageKey('calendar.${t.id}'),
        initiallyExpanded: !several,
        shape: const Border(),
        leading: Icon(
          failed == null ? Icons.cloud_done_outlined : Icons.error_outline,
          color: failed == null ? null : cs.error,
        ),
        title: Text(t.host, overflow: TextOverflow.ellipsis),
        subtitle: Text(
          several
              ? '${main ? '${l.calendarMain} · ' : ''}${t.username}\n$chosen'
              : t.username,
          overflow: TextOverflow.ellipsis,
          maxLines: 2,
        ),
        expandedCrossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          heading(l.calendarChoose),
          RadioGroup<String>(
            groupValue: t.calendar,
            onChanged: (v) => v == null ? null : change(calendar: v),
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
          if (several &&
              t.id.isNotEmpty &&
              (accounts.length > 1 ||
                  accounts.any((a) => a.aliases.isNotEmpty))) ...[
            heading(l.calendarAccounts),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  AddressPicker(
                    name: 'calendar.for',
                    single: ref.watch(singleAddressesProvider),
                    picked: (
                      accounts: t.accounts.toSet(),
                      addresses: t.addresses.toSet(),
                    ),
                    elsewhere: {
                      for (final o
                          in ref.watch(calendarsProvider).value ??
                              const <CalendarTarget>[])
                        if (o.id != t.id) ...o.addresses,
                    },
                    onChanged: (p) => change(
                      accounts: p.accounts.toList(),
                      addresses: ref.read(singleAddressesProvider)
                          ? p.addresses.toList()
                          : null,
                    ),
                  ),
                  const SizedBox(height: 4),
                  Text(
                    main ? l.calendarAccountsMain : l.calendarAccountsHint,
                    style: theme.textTheme.bodySmall?.copyWith(
                      color: cs.onSurfaceVariant,
                    ),
                  ),
                ],
              ),
            ),
          ],
          SwitchListTile(
            key: const Key('calendar.auto'),
            title: Text(l.calendarAuto),
            subtitle: Text(l.calendarAutoHint),
            value: t.auto,
            onChanged: (v) => change(auto: v),
          ),
          if (failed != null)
            ListTile(
              key: const Key('calendar.error'),
              leading: Icon(Icons.error_outline, color: cs.error),
              title: Text(l.calendarAutoFailed),
              subtitle: Text(describeError(l, BadRequestException(failed))),
            ),
          Padding(
            padding: const EdgeInsets.fromLTRB(8, 4, 8, 12),
            child: Wrap(
              spacing: 8,
              children: [
                if (!main)
                  TextButton(
                    key: const Key('calendar.main'),
                    onPressed: () => change(main: true),
                    child: Text(l.calendarMakeMain),
                  ),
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
      ),
    );
  }
}
