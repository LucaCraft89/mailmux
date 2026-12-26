import 'dart:async';

import '../compose/saved_texts.dart';
import '../compose/format_default.dart';
import '../compose/outbox.dart';

import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/offline/offline_cache.dart';

import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/haptics.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../theme/theme_controller.dart';
import '../theme/theme_screen.dart';
import '../ai/ai.dart';
import '../ai/digest.dart';
import 'about.dart';
import 'activity_screen.dart';
import 'agents_screen.dart';
import 'away_screen.dart';
import 'ai_private_screen.dart';
import 'calendar_screen.dart';
import 'push_settings.dart';
import 'password_settings.dart';
import 'passkey_settings.dart';
import 'sso_settings.dart';
import 'totp_settings.dart';
import '../theme/theme_settings.dart';
import '../../core/toast/toast.dart';
import '../shell/layout_prefs.dart';
import 'customize_screen.dart';
import 'rules_screen.dart';
import 'settings_search.dart';
import 'signatures_screen.dart';
import 'tabs_screen.dart';
import '../mail/inbox_tabs.dart';
import '../mail/labels.dart';
import '../mail/tabs.dart';
import '../mail/newsletters.dart';
import '../mail/senders.dart';
import '../mail/storage.dart';
import '../../core/widgets/page_column.dart';
import 'contacts_screen.dart';
import '../../core/widgets/loading.dart';

final sessionsProvider = FutureProvider.autoDispose<List<SessionInfo>>(
  (ref) => ref.watch(apiProvider).sessions(),
);

class SettingsScreen extends ConsumerWidget {
  const SettingsScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final user = ref.watch(currentUserProvider);
    return Scaffold(
      appBar: AppBar(title: Text(l.settings)),
      body: PageColumn(
        maxWidth: 760,
        child: SettingsSearch(
          child: Padding(
            padding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                if (user != null)
                  ListTile(
                    leading: CircleAvatar(
                      child: Text(
                        user.displayName.isEmpty
                            ? '?'
                            : user.displayName[0].toUpperCase(),
                      ),
                    ),
                    title: Text(
                      user.displayName.isEmpty ? user.email : user.displayName,
                    ),
                    subtitle: Text(user.email),
                  ),
                _Section(
                  title: l.appearance,
                  child: const ThemeSettingsPanel(),
                ),
                Padding(
                  padding: const EdgeInsets.only(top: 16),
                  child: Card.outlined(
                    clipBehavior: Clip.antiAlias,
                    child: ListTile(
                      key: const Key('settings.customize'),
                      leading: const Icon(Icons.tune),
                      title: Text(l.customize),
                      subtitle: Text(l.customizeHint),
                      trailing: const Icon(Icons.chevron_right),
                      onTap: () => Navigator.of(context).push(
                        MaterialPageRoute<void>(
                          builder: (_) => const CustomizeScreen(),
                        ),
                      ),
                    ),
                  ),
                ),
                Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: Card.outlined(
                    clipBehavior: Clip.antiAlias,
                    child: ListTile(
                      key: const Key('settings.rules'),
                      leading: const Icon(Icons.filter_alt_outlined),
                      title: Text(l.rules),
                      subtitle: Text(l.rulesHint),
                      trailing: const Icon(Icons.chevron_right),
                      onTap: () => Navigator.of(context).push(
                        MaterialPageRoute<void>(
                          builder: (_) => const RulesScreen(),
                        ),
                      ),
                    ),
                  ),
                ),
                Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: Card.outlined(
                    clipBehavior: Clip.antiAlias,
                    child: ListTile(
                      key: const Key('settings.contacts'),
                      leading: const Icon(Icons.contacts_outlined),
                      title: Text(l.contactsTitle),
                      subtitle: Text(l.contactsHint),
                      trailing: const Icon(Icons.chevron_right),
                      onTap: () => Navigator.of(context).push(
                        MaterialPageRoute<void>(
                          builder: (_) => const ContactsScreen(),
                        ),
                      ),
                    ),
                  ),
                ),
                const Padding(
                  padding: EdgeInsets.only(top: 8),
                  child: Card.outlined(
                    clipBehavior: Clip.antiAlias,
                    child: AwayTile(),
                  ),
                ),
                const Padding(
                  padding: EdgeInsets.only(top: 8),
                  child: CalendarTile(key: Key('settings.calendar')),
                ),
                Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: Card.outlined(
                    clipBehavior: Clip.antiAlias,
                    child: ListTile(
                      key: const Key('settings.newsletters'),
                      leading: const Icon(Icons.unsubscribe_outlined),
                      title: Text(l.newsletters),
                      subtitle: Text(l.newslettersHint),
                      trailing: const Icon(Icons.chevron_right),
                      onTap: () => Navigator.of(context).push(
                        MaterialPageRoute<void>(
                          builder: (_) => const NewslettersScreen(),
                        ),
                      ),
                    ),
                  ),
                ),
                Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: Card.outlined(
                    clipBehavior: Clip.antiAlias,
                    child: ListTile(
                      key: const Key('settings.storage'),
                      leading: const Icon(Icons.storage_outlined),
                      title: Text(l.storage),
                      subtitle: Text(l.storageSettingHint),
                      trailing: const Icon(Icons.chevron_right),
                      onTap: () => Navigator.of(context).push(
                        MaterialPageRoute<void>(
                          builder: (_) => const StorageScreen(),
                        ),
                      ),
                    ),
                  ),
                ),
                Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: Card.outlined(
                    clipBehavior: Clip.antiAlias,
                    child: ListTile(
                      key: const Key('settings.senders'),
                      leading: const Icon(Icons.block),
                      title: Text(l.sendersTitle),
                      subtitle: Text(l.sendersHint),
                      trailing: const Icon(Icons.chevron_right),
                      onTap: () => Navigator.of(context).push(
                        MaterialPageRoute<void>(
                          builder: (_) => const SendersScreen(),
                        ),
                      ),
                    ),
                  ),
                ),
                Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: Card.outlined(
                    clipBehavior: Clip.antiAlias,
                    child: ListTile(
                      key: const Key('settings.labels'),
                      leading: const Icon(Icons.label_outline),
                      title: Text(l.labelsManage),
                      subtitle: Text(l.labelsManageHint),
                      trailing: const Icon(Icons.chevron_right),
                      onTap: () => Navigator.of(context).push(
                        MaterialPageRoute<void>(
                          builder: (_) => const LabelsScreen(),
                        ),
                      ),
                    ),
                  ),
                ),
                Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: Card.outlined(
                    clipBehavior: Clip.antiAlias,
                    child: ListTile(
                      key: const Key('settings.agents'),
                      leading: const Icon(Icons.smart_toy_outlined),
                      title: Text(l.agentsTitle),
                      subtitle: Text(l.agentsHint),
                      trailing: const Icon(Icons.chevron_right),
                      onTap: () => Navigator.of(context).push(
                        MaterialPageRoute<void>(
                          builder: (_) => const AgentsScreen(),
                        ),
                      ),
                    ),
                  ),
                ),
                Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: Card.outlined(
                    clipBehavior: Clip.antiAlias,
                    child: ListTile(
                      key: const Key('settings.aiPrivate'),
                      leading: const Icon(Icons.visibility_off_outlined),
                      title: Text(l.aiPrivateTitle),
                      subtitle: Text(l.aiPrivateHint),
                      trailing: const Icon(Icons.chevron_right),
                      onTap: () => Navigator.of(context).push(
                        MaterialPageRoute<void>(
                          builder: (_) => const AiPrivateScreen(),
                        ),
                      ),
                    ),
                  ),
                ),
                if (ref.watch(aiStatusProvider).value != null)
                  Padding(
                    padding: const EdgeInsets.only(top: 8),
                    child: Card.outlined(
                      clipBehavior: Clip.antiAlias,
                      child: SwitchListTile(
                        key: const Key('settings.ai'),
                        secondary: const Icon(Icons.auto_awesome_outlined),
                        title: Text(l.aiShow),
                        subtitle: Text(l.aiShowHint),
                        value: !ref.watch(aiHiddenProvider),
                        onChanged: (on) {
                          hideAi(ref, !on);
                          if (!on) unawaited(forgetDigest(ref));
                        },
                      ),
                    ),
                  ),
                _Section(
                  title: l.sendingSection,
                  child: Column(
                    children: [
                      const UndoSendPanel(),
                      const DefaultFormatPanel(),
                      ListTile(
                        key: const Key('settings.signatures'),
                        contentPadding: EdgeInsets.zero,
                        title: Text(l.signatures),
                        subtitle: Text(l.signaturesHint),
                        trailing: const Icon(Icons.chevron_right),
                        onTap: () => Navigator.of(context).push(
                          MaterialPageRoute<void>(
                            builder: (_) => const SignaturesScreen(),
                          ),
                        ),
                      ),
                      ListTile(
                        key: const Key('settings.texts'),
                        contentPadding: EdgeInsets.zero,
                        title: Text(l.savedTexts),
                        subtitle: Text(l.savedTextsHint),
                        trailing: const Icon(Icons.chevron_right),
                        onTap: () => Navigator.of(context).push(
                          MaterialPageRoute<void>(
                            builder: (_) => const SavedTextsScreen(),
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
                _Section(
                  key: const Key('section.notifications'),
                  title: l.notifications,
                  child: const NotificationsPanel(),
                ),
                if (ref.watch(offlineStoreProvider) != null)
                  _Section(
                    title: l.offlineSection,
                    child: SwitchListTile(
                      key: const Key('offline.toggle'),
                      contentPadding: EdgeInsets.zero,
                      title: Text(l.offlineKeep),
                      subtitle: Text(l.offlineKeepHint),
                      value: ref.watch(offlineMailProvider),
                      onChanged: ref.read(offlineMailProvider.notifier).set,
                    ),
                  ),
                _Section(
                  key: const Key('section.security'),
                  title: l.security,
                  child: const Column(
                    children: [
                      PasswordPanel(),
                      Divider(height: 32),
                      PasskeyPanel(),
                      Divider(height: 32),
                      SsoPanel(),
                      TotpPanel(),
                    ],
                  ),
                ),
                _Section(
                  key: const Key('section.sessions'),
                  title: l.sessions,
                  child: Column(
                    children: [
                      const _SessionsPanel(),
                      ListTile(
                        key: const Key('settings.activity'),
                        contentPadding: EdgeInsets.zero,
                        leading: const Icon(Icons.history),
                        title: Text(l.activity),
                        subtitle: Text(l.activityHint),
                        trailing: const Icon(Icons.chevron_right),
                        onTap: () => Navigator.of(context).push(
                          MaterialPageRoute<void>(
                            builder: (_) => const ActivityScreen(),
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
                const SizedBox(height: 16),
                Center(
                  child: FilledButton.tonalIcon(
                    key: const Key('settings.logout'),
                    onPressed: () async {
                      final letters = ref
                          .read(offlineCacheProvider)
                          .letters
                          .all;
                      if (letters.isNotEmpty &&
                          !await _dropLetters(context, letters.length)) {
                        return;
                      }
                      if (!context.mounted) return;
                      Navigator.of(context).popUntil((r) => r.isFirst);
                      await ref.read(sessionProvider.notifier).logout();
                    },
                    icon: const Icon(Icons.logout),
                    label: Text(l.logout),
                  ),
                ),
                _Section(
                  key: const Key('section.about'),
                  title: l.about,
                  child: const AboutPanel(),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _Section extends StatelessWidget {
  const _Section({super.key, required this.title, required this.child});
  final String title;
  final Widget child;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(top: 16),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(4, 0, 4, 8),
          child: Text(title, style: Theme.of(context).textTheme.titleMedium),
        ),
        Card.outlined(
          child: Padding(padding: const EdgeInsets.all(16), child: child),
        ),
      ],
    ),
  );
}

class ThemeSettingsPanel extends ConsumerWidget {
  const ThemeSettingsPanel({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final s = ref.watch(themeSettingsProvider);
    final ctrl = ref.read(themeSettingsProvider.notifier);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(l.themeMode, style: Theme.of(context).textTheme.labelLarge),
        const SizedBox(height: 8),
        SegmentedButton<ThemeMode>(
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
        const SizedBox(height: 16),
        Text(l.seedColor, style: Theme.of(context).textTheme.labelLarge),
        const SizedBox(height: 8),
        const SeedPicker(),
        const SizedBox(height: 8),
        ListTile(
          key: const Key('theme.more'),
          contentPadding: EdgeInsets.zero,
          leading: const Icon(Icons.palette_outlined),
          title: Text(l.themeMore),
          subtitle: Text(l.themeMoreHint),
          trailing: const Icon(Icons.chevron_right),
          onTap: () => Navigator.of(
            context,
          ).push(MaterialPageRoute<void>(builder: (_) => const ThemeScreen())),
        ),
        const SizedBox(height: 16),
        Text(l.density, style: Theme.of(context).textTheme.labelLarge),
        const SizedBox(height: 8),
        SegmentedButton<AppDensity>(
          key: const Key('layout.density'),
          // No check mark: three labels must fit a phone without wrapping.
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
        const SizedBox(height: 16),
        Text(l.readingPane, style: Theme.of(context).textTheme.labelLarge),
        const SizedBox(height: 8),
        Consumer(
          builder: (context, ref, _) => SegmentedButton<ReadingPane>(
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
        ),
        const SizedBox(height: 4),
        Text(
          l.readingPaneHint,
          style: Theme.of(context).textTheme.bodySmall
              ?.copyWith(color: Theme.of(context).colorScheme.onSurfaceVariant),
        ),
        const SizedBox(height: 8),
        SwitchListTile(
          key: const Key('settings.darkMail'),
          contentPadding: EdgeInsets.zero,
          title: Text(l.darkMail),
          subtitle: Text(l.darkMailHint),
          value: ref.watch(darkMailProvider),
          onChanged: (v) => ref.read(darkMailProvider.notifier).set(v),
        ),
        SwitchListTile(
          key: const Key('settings.wideMail'),
          contentPadding: EdgeInsets.zero,
          title: Text(l.wideMail),
          subtitle: Text(l.wideMailHint),
          value: ref.watch(wideMailProvider),
          onChanged: (v) => ref.read(wideMailProvider.notifier).set(v),
        ),
        SwitchListTile(
          key: const Key('settings.filePills'),
          contentPadding: EdgeInsets.zero,
          title: Text(l.filePills),
          subtitle: Text(l.filePillsHint),
          value: ref.watch(filePillsProvider),
          onChanged: (v) => ref.read(filePillsProvider.notifier).set(v),
        ),
        SwitchListTile(
          key: const Key('settings.askImages'),
          contentPadding: EdgeInsets.zero,
          title: Text(l.askImages),
          subtitle: Text(l.askImagesHint),
          value: ref.watch(askImagesProvider),
          onChanged: (v) => ref.read(askImagesProvider.notifier).set(v),
        ),
        SwitchListTile(
          key: const Key('settings.inboxTabs'),
          contentPadding: EdgeInsets.zero,
          title: Text(l.inboxTabs),
          subtitle: Text(l.inboxTabsHint),
          value: ref.watch(inboxTabsProvider),
          onChanged: (v) => ref.read(inboxTabsProvider.notifier).set(v),
        ),
        if (ref.watch(canMoveToTabProvider))
          ListTile(
            key: const Key('settings.ownTabs'),
            contentPadding: EdgeInsets.zero,
            title: Text(l.tabsManage),
            subtitle: Text(l.tabsManageHint),
            trailing: const Icon(Icons.chevron_right),
            onTap: () => Navigator.of(
              context,
            ).push(MaterialPageRoute<void>(builder: (_) => const TabsScreen())),
          ),
        SwitchListTile(
          key: const Key('settings.expressive'),
          contentPadding: EdgeInsets.zero,
          title: Text(l.expressiveStyle),
          subtitle: Text(l.expressiveStyleHint),
          value: s.expressive,
          onChanged: (v) => ctrl.update((t) => t.copyWith(expressive: v)),
        ),
        if (hapticsSupported)
          SwitchListTile(
            key: const Key('haptics.switch'),
            contentPadding: EdgeInsets.zero,
            title: Text(l.hapticFeedback),
            subtitle: Text(l.hapticFeedbackHint),
            value: ref.watch(hapticsEnabledProvider),
            onChanged: ref.read(hapticsEnabledProvider.notifier).set,
          ),
        SwitchListTile(
          key: const Key('theme.sync'),
          contentPadding: EdgeInsets.zero,
          title: Text(l.appearanceSync),
          subtitle: Text(l.appearanceSyncHint),
          value: ref.watch(appearanceSyncProvider),
          onChanged: (v) => ctrl.setSync(v),
        ),
      ],
    );
  }
}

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

/// Asks before signing out loses what was written without the server.
Future<bool> _dropLetters(BuildContext context, int count) async {
  final l = context.l10n;
  return await showDialog<bool>(
        context: context,
        builder: (c) => AlertDialog(
          title: Text(l.logout),
          content: Text(l.logoutDropsLetters(count)),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(c, false),
              child: Text(l.cancel),
            ),
            FilledButton(
              key: const Key('settings.logout.confirm'),
              onPressed: () => Navigator.pop(c, true),
              child: Text(l.logout),
            ),
          ],
        ),
      ) ??
      false;
}
