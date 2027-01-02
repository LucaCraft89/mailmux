import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/home_widget/home_widget.dart';
import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/haptics.dart';
import '../../core/offline/offline_cache.dart';
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../core/widgets/loading.dart';
import '../../core/widgets/page_column.dart';
import '../../l10n/l10n.dart';
import '../ai/ai.dart';
import '../ai/digest.dart';
import '../auth/session_controller.dart';
import '../compose/format_default.dart';
import '../compose/saved_texts.dart';
import '../lock/app_lock.dart';
import '../mail/after_action.dart';
import '../mail/inbox_tabs.dart';
import '../mail/labels.dart';
import '../mail/newsletters.dart';
import '../mail/senders.dart';
import '../mail/storage.dart';
import '../mail/tabs.dart';
import '../shell/layout_prefs.dart';
import '../theme/theme_controller.dart';
import '../theme/theme_screen.dart';
import '../theme/theme_settings.dart';
import 'about.dart';
import 'activity_screen.dart';
import 'agents_screen.dart';
import 'ai_private_screen.dart';
import 'passkey_settings.dart';
import 'pgp_keys.dart';
import 'password_settings.dart';
import 'push_settings.dart';
import 'settings_layout.dart';
import 'sso_settings.dart';
import 'tab_notices.dart';
import 'tabs_screen.dart';
import 'totp_settings.dart';

final sessionsProvider = FutureProvider.autoDispose<List<SessionInfo>>(
  (ref) => ref.watch(apiProvider).sessions(),
);

/// The pages behind the settings page.
enum SettingsPage {
  signIn,
  look,
  notifications,
  reading,
  writing,
  inbox,
  ai,
  device,
  about;

  String title(AppLocalizations l) => switch (this) {
    signIn => l.settingsSignIn,
    look => l.appearance,
    notifications => l.notifications,
    reading => l.settingsReading,
    writing => l.settingsWriting,
    inbox => l.settingsInbox,
    ai => l.settingsAi,
    device => l.thisDevice,
    about => l.about,
  };

  WidgetBuilder get open =>
      (_) => SettingsPageScreen(this);
}

class SettingsPageScreen extends ConsumerWidget {
  const SettingsPageScreen(this.page, {super.key, this.targets = const []});
  final SettingsPage page;

  /// The place to point out, see [SettingsScroll].
  final List<String> targets;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    return Scaffold(
      appBar: AppBar(title: Text(page.title(l))),
      body: PageColumn(
        maxWidth: 760,
        child: SizedBox.expand(
          child: SettingsScroll(
            targets: targets,
            child: Padding(
              padding: const EdgeInsets.fromLTRB(16, 0, 16, 24),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: switch (page) {
                  SettingsPage.signIn => _signIn(l, ref),
                  SettingsPage.look => _look(l, ref),
                  SettingsPage.notifications => const [
                    SettingsGroup(
                      rows: [SettingsBox(child: NotificationsPanel())],
                    ),
                    TabNotices(),
                  ],
                  SettingsPage.reading => _reading(context, l, ref),
                  SettingsPage.writing => _writing(l),
                  SettingsPage.inbox => _inbox(l, ref),
                  SettingsPage.ai => _ai(l, ref),
                  SettingsPage.device => _device(l, ref),
                  SettingsPage.about => const [
                    SettingsGroup(rows: [SettingsBox(child: AboutPanel())]),
                  ],
                },
              ),
            ),
          ),
        ),
      ),
    );
  }
}

List<Widget> _signIn(AppLocalizations l, WidgetRef ref) => [
  SettingsGroup(
    key: const Key('section.security'),
    title: l.security,
    rows: [
      const SettingsBox(child: PasswordPanel()),
      const SettingsBox(child: PasskeyPanel()),
      if (ref.watch(ssoStatusProvider).value?.name != null)
        const SettingsBox(child: SsoPanel()),
      const SettingsBox(child: TotpPanel()),
      if (ref.watch(pgpKeysProvider).value != null)
        SettingsRow(
          key: const Key('settings.pgp'),
          icon: Icons.enhanced_encryption_outlined,
          title: l.pgpTitle,
          hint: l.pgpHint,
          page: (_) => const PgpKeysScreen(),
        ),
    ],
  ),
  SettingsGroup(
    key: const Key('section.sessions'),
    title: l.sessions,
    rows: [
      const SettingsBox(child: _SessionsPanel()),
      SettingsRow(
        key: const Key('settings.activity'),
        icon: Icons.history,
        title: l.activity,
        hint: l.activityHint,
        page: (_) => const ActivityScreen(),
      ),
    ],
  ),
];

List<Widget> _look(AppLocalizations l, WidgetRef ref) {
  final s = ref.watch(themeSettingsProvider);
  final ctrl = ref.read(themeSettingsProvider.notifier);
  return [
    SettingsGroup(
      rows: [
        SettingsBox(
          title: l.themeMode,
          child: SegmentedButton<ThemeMode>(
            key: const Key('theme.mode'),
            showSelectedIcon: false,
            segments: [
              ButtonSegment(
                value: ThemeMode.system,
                icon: const Icon(Icons.brightness_auto),
                label: _oneLine(l.themeSystem),
              ),
              ButtonSegment(
                value: ThemeMode.light,
                icon: const Icon(Icons.light_mode),
                label: _oneLine(l.themeLight),
              ),
              ButtonSegment(
                value: ThemeMode.dark,
                icon: const Icon(Icons.dark_mode),
                label: _oneLine(l.themeDark),
              ),
            ],
            selected: {s.themeMode},
            onSelectionChanged: (v) =>
                ctrl.update((t) => t.copyWith(themeMode: v.first)),
          ),
        ),
        SettingsBox(
          key: const Key('theme.seed'),
          title: l.seedColor,
          child: const SeedPicker(),
        ),
        SettingsBox(
          title: l.density,
          child: SegmentedButton<AppDensity>(
            key: const Key('layout.density'),
            showSelectedIcon: false,
            segments: [
              ButtonSegment(
                value: AppDensity.comfortable,
                label: _oneLine(l.densityComfortable),
              ),
              ButtonSegment(
                value: AppDensity.standard,
                label: _oneLine(l.densityStandard),
              ),
              ButtonSegment(
                value: AppDensity.compact,
                label: _oneLine(l.densityCompact),
              ),
            ],
            selected: {s.density},
            onSelectionChanged: (v) =>
                ctrl.update((t) => t.copyWith(density: v.first)),
          ),
        ),
        SettingsRow(
          key: const Key('theme.more'),
          icon: Icons.palette_outlined,
          title: l.themeMore,
          hint: l.themeMoreHint,
          page: (_) => const ThemeScreen(),
        ),
        SwitchListTile(
          key: const Key('settings.expressive'),
          title: Text(l.expressiveStyle),
          subtitle: Text(l.expressiveStyleHint),
          value: s.expressive,
          onChanged: (v) => ctrl.update((t) => t.copyWith(expressive: v)),
        ),
      ],
    ),
  ];
}

List<Widget> _reading(BuildContext context, AppLocalizations l, WidgetRef ref) {
  final t = Theme.of(context);
  return [
    SettingsGroup(
      rows: [
        SwitchListTile(
          key: const Key('settings.darkMail'),
          title: Text(l.darkMail),
          subtitle: Text(l.darkMailHint),
          value: ref.watch(darkMailProvider),
          onChanged: ref.read(darkMailProvider.notifier).set,
        ),
        SwitchListTile(
          key: const Key('settings.wideMail'),
          title: Text(l.wideMail),
          subtitle: Text(l.wideMailHint),
          value: ref.watch(wideMailProvider),
          onChanged: ref.read(wideMailProvider.notifier).set,
        ),
        SwitchListTile(
          key: const Key('settings.askImages'),
          title: Text(l.askImages),
          subtitle: Text(l.askImagesHint),
          value: ref.watch(askImagesProvider),
          onChanged: ref.read(askImagesProvider.notifier).set,
        ),
        SwitchListTile(
          key: const Key('settings.filePills'),
          title: Text(l.filePills),
          subtitle: Text(l.filePillsHint),
          value: ref.watch(filePillsProvider),
          onChanged: ref.read(filePillsProvider.notifier).set,
        ),
        SettingsBox(
          title: l.afterAction,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              SegmentedButton<AfterAction>(
                key: const Key('settings.afterAction'),
                showSelectedIcon: false,
                segments: [
                  ButtonSegment(
                    value: AfterAction.list,
                    label: _oneLine(l.afterList),
                  ),
                  ButtonSegment(
                    value: AfterAction.next,
                    label: _oneLine(l.afterNext),
                  ),
                  ButtonSegment(
                    value: AfterAction.previous,
                    label: _oneLine(l.afterPrevious),
                  ),
                ],
                selected: {ref.watch(afterActionProvider)},
                onSelectionChanged: (v) =>
                    ref.read(afterActionProvider.notifier).set(v.first),
              ),
              const SizedBox(height: 4),
              Text(
                l.afterActionHint,
                style: t.textTheme.bodySmall?.copyWith(
                  color: t.colorScheme.onSurfaceVariant,
                ),
              ),
            ],
          ),
        ),
        SettingsBox(
          title: l.readingPane,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              SegmentedButton<ReadingPane>(
                key: const Key('layout.readingPane'),
                showSelectedIcon: false,
                segments: [
                  ButtonSegment(
                    value: ReadingPane.right,
                    icon: const Icon(Icons.vertical_split_outlined),
                    label: _oneLine(l.readingPaneRight),
                  ),
                  ButtonSegment(
                    value: ReadingPane.below,
                    icon: const Icon(Icons.horizontal_split_outlined),
                    label: _oneLine(l.readingPaneBelow),
                  ),
                  ButtonSegment(
                    value: ReadingPane.none,
                    icon: const Icon(Icons.view_list_outlined),
                    label: _oneLine(l.readingPaneNone),
                  ),
                ],
                selected: {ref.watch(readingPaneProvider)},
                onSelectionChanged: (v) =>
                    ref.read(readingPaneProvider.notifier).set(v.first),
              ),
              const SizedBox(height: 4),
              Text(
                l.readingPaneHint,
                style: t.textTheme.bodySmall?.copyWith(
                  color: t.colorScheme.onSurfaceVariant,
                ),
              ),
            ],
          ),
        ),
      ],
    ),
  ];
}

List<Widget> _writing(AppLocalizations l) => [
  SettingsGroup(
    rows: [
      const DefaultFormatPanel(),
      SettingsRow(
        key: const Key('settings.texts'),
        icon: Icons.short_text,
        title: l.savedTexts,
        hint: l.savedTextsHint,
        page: (_) => const SavedTextsScreen(),
      ),
    ],
  ),
];

List<Widget> _inbox(AppLocalizations l, WidgetRef ref) => [
  SettingsGroup(
    title: l.settingsOrder,
    rows: [
      SwitchListTile(
        key: const Key('settings.inboxTabs'),
        title: Text(l.inboxTabs),
        subtitle: Text(l.inboxTabsHint),
        value: ref.watch(inboxTabsProvider),
        onChanged: ref.read(inboxTabsProvider.notifier).set,
      ),
      if (ref.watch(canMoveToTabProvider))
        SettingsRow(
          key: const Key('settings.ownTabs'),
          icon: Icons.tab_outlined,
          title: l.tabsManage,
          hint: l.tabsManageHint,
          page: (_) => const TabsScreen(),
        ),
      SettingsRow(
        key: const Key('settings.labels'),
        icon: Icons.label_outline,
        title: l.labelsManage,
        hint: l.labelsManageHint,
        page: (_) => const LabelsScreen(),
      ),
    ],
  ),
  SettingsGroup(
    title: l.settingsCleanUp,
    rows: [
      SettingsRow(
        key: const Key('settings.newsletters'),
        icon: Icons.unsubscribe_outlined,
        title: l.newsletters,
        hint: l.newslettersHint,
        page: (_) => const NewslettersScreen(),
      ),
      SettingsRow(
        key: const Key('settings.senders'),
        icon: Icons.block,
        title: l.sendersTitle,
        hint: l.sendersHint,
        page: (_) => const SendersScreen(),
      ),
      SettingsRow(
        key: const Key('settings.storage'),
        icon: Icons.storage_outlined,
        title: l.storage,
        hint: l.storageSettingHint,
        page: (_) => const StorageScreen(),
      ),
    ],
  ),
];

List<Widget> _ai(AppLocalizations l, WidgetRef ref) => [
  SettingsGroup(
    rows: [
      if (ref.watch(aiStatusProvider).value != null)
        SwitchListTile(
          key: const Key('settings.ai'),
          title: Text(l.aiShow),
          subtitle: Text(l.aiShowHint),
          value: !ref.watch(aiHiddenProvider),
          onChanged: (on) {
            hideAi(ref, !on);
            if (!on) unawaited(forgetDigest(ref));
          },
        ),
      SettingsRow(
        key: const Key('settings.aiPrivate'),
        icon: Icons.visibility_off_outlined,
        title: l.aiPrivateTitle,
        hint: l.aiPrivateHint,
        page: (_) => const AiPrivateScreen(),
      ),
      SettingsRow(
        key: const Key('settings.agents'),
        icon: Icons.smart_toy_outlined,
        title: l.agentsTitle,
        hint: l.agentsHint,
        page: (_) => const AgentsScreen(),
      ),
    ],
  ),
];

List<Widget> _device(AppLocalizations l, WidgetRef ref) => [
  SettingsGroup(
    rows: [
      if (ref.watch(canAddHomeWidgetProvider).value ?? false)
        ListTile(
          key: const Key('home_widget.add'),
          title: Text(l.homeWidget),
          subtitle: Text(l.homeWidgetHint),
          trailing: const Icon(Icons.add),
          onTap: () => ref.read(homeWidgetProvider)?.add(),
        ),
      if (ref.watch(screenLockProvider).value != null) const AppLockSetting(),
      if (ref.watch(offlineStoreProvider) != null)
        SwitchListTile(
          key: const Key('offline.toggle'),
          title: Text(l.offlineKeep),
          subtitle: Text(l.offlineKeepHint),
          value: ref.watch(offlineMailProvider),
          onChanged: ref.read(offlineMailProvider.notifier).set,
        ),
      if (hapticsSupported)
        SwitchListTile(
          key: const Key('haptics.switch'),
          title: Text(l.hapticFeedback),
          subtitle: Text(l.hapticFeedbackHint),
          value: ref.watch(hapticsEnabledProvider),
          onChanged: ref.read(hapticsEnabledProvider.notifier).set,
        ),
      SwitchListTile(
        key: const Key('theme.sync'),
        title: Text(l.appearanceSync),
        subtitle: Text(l.appearanceSyncHint),
        value: ref.watch(appearanceSyncProvider),
        onChanged: (v) => ref.read(themeSettingsProvider.notifier).setSync(v),
      ),
    ],
  ),
];

class _SessionsPanel extends ConsumerStatefulWidget {
  const _SessionsPanel();

  @override
  ConsumerState<_SessionsPanel> createState() => _SessionsPanelState();
}

class _SessionsPanelState extends ConsumerState<_SessionsPanel> {
  /// How many devices are listed until the user wants all.
  static const _few = 4;
  bool _all = false;

  Future<void> _signOutOthers() async {
    final l = context.l10n;
    final sure = await showDialog<bool>(
      context: context,
      builder: (c) => AlertDialog(
        title: Text(l.sessionsRevokeOthers),
        content: Text(l.sessionsRevokeOthersHint),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(c, false),
            child: Text(l.cancel),
          ),
          FilledButton(
            key: const Key('sessions.revokeOthers.confirm'),
            onPressed: () => Navigator.pop(c, true),
            child: Text(l.logout),
          ),
        ],
      ),
    );
    if (sure != true || !mounted) return;
    try {
      await ref.read(apiProvider).revokeOtherSessions();
      ref.invalidate(sessionsProvider);
    } on ApiException catch (e) {
      if (mounted) context.toasts.error(describeError(l, e));
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final locale = Localizations.localeOf(context).toLanguageTag();
    final async = ref.watch(sessionsProvider);
    return async.when(
      loading: () => const Loading(),
      error: (e, _) => Text(describeError(l, e)),
      data: (list) => Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          for (final s in [
            ...list.where((s) => s.current),
            ...list.where((s) => !s.current),
          ].take(_all ? list.length : _few))
            ListTile(
              contentPadding: EdgeInsets.zero,
              leading: Icon(s.current ? Icons.smartphone : Icons.devices_other),
              title: Text(s.deviceName),
              subtitle: Text(
                '${s.current ? '${l.thisDevice} · ' : ''}${l.lastSeen(formatFullDate(s.lastSeen ?? s.createdAt, locale: locale))}',
              ),
              trailing: TextButton(
                onPressed: () async {
                  try {
                    await ref.read(apiProvider).revokeSession(s.id);
                    if (s.current) {
                      if (context.mounted) {
                        Navigator.of(context).popUntil((r) => r.isFirst);
                      }
                      await ref.read(sessionProvider.notifier).expire();
                    } else {
                      ref.invalidate(sessionsProvider);
                    }
                  } on ApiException catch (e) {
                    if (context.mounted) {
                      context.toasts.error(describeError(l, e));
                    }
                  }
                },
                child: Text(l.revoke),
              ),
            ),
          if (list.length > _few)
            TextButton(
              key: const Key('sessions.all'),
              onPressed: () => setState(() => _all = !_all),
              child: Text(
                _all ? l.showLess : l.sessionsMore(list.length - _few),
              ),
            ),
          if (list.length > 1)
            TextButton(
              key: const Key('sessions.revokeOthers'),
              onPressed: _signOutOthers,
              child: Text(l.sessionsRevokeOthers),
            ),
        ],
      ),
    );
  }
}

/// A segment label that shrinks a little rather than wrap on narrow phones.
Widget _oneLine(String s) => FittedBox(
  fit: BoxFit.scaleDown,
  child: Text(s, maxLines: 1, softWrap: false),
);
