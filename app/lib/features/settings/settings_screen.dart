import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../core/haptics.dart';
import '../../core/offline/offline_cache.dart';
import '../../core/widgets/page_column.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../accounts/accounts_screen.dart';
import '../auth/session_controller.dart';
import '../compose/outbox.dart';
import '../lock/app_lock.dart';
import '../theme/theme_controller.dart';
import 'away_screen.dart';
import 'calendar_screen.dart';
import 'contacts_screen.dart';
import 'customize_screen.dart';
import 'push_settings.dart';
import 'rules_screen.dart';
import 'settings_layout.dart';
import 'settings_pages.dart';
import 'settings_search.dart';
import 'signatures_screen.dart';

class SettingsScreen extends ConsumerWidget {
  const SettingsScreen({super.key});

  Future<void> _signOut(BuildContext context, WidgetRef ref) async {
    final letters = ref.read(offlineCacheProvider).letters.all;
    if (letters.isNotEmpty && !await _dropLetters(context, letters.length)) {
      return;
    }
    if (!context.mounted) return;
    Navigator.of(context).popUntil((r) => r.isFirst);
    await ref.read(sessionProvider.notifier).logout();
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final user = ref.watch(currentUserProvider);
    final accounts = ref.watch(accountsProvider).value;
    final calendars = ref.watch(calendarsProvider).value ?? const [];
    final push = ref.watch(pushEnabledProvider).value;
    final mode = switch (ref.watch(
      themeSettingsProvider.select((s) => s.themeMode),
    )) {
      ThemeMode.system => l.settingsLikeDevice,
      ThemeMode.light => l.themeLight,
      ThemeMode.dark => l.themeDark,
    };
    final device = [
      if (ref.watch(screenLockProvider).value != null) l.appLock,
      if (ref.watch(offlineStoreProvider) != null) l.settingsOfflineMail,
      if (hapticsSupported) l.hapticFeedback,
    ];
    SettingsRow page(SettingsPage p, IconData icon, String? hint) =>
        SettingsRow(
          key: Key('settings.page.${p.name}'),
          icon: icon,
          title: p.title(l),
          hint: hint,
          page: p.open,
        );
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
                if (user != null) SettingsGroup(rows: [_Me(user)]),
                SettingsGroup(
                  title: l.settingsEveryday,
                  rows: [
                    SettingsRow(
                      key: const Key('settings.accounts'),
                      icon: Icons.alternate_email,
                      title: l.settingsAccounts,
                      hint: accounts == null
                          ? null
                          : l.settingsConnected(accounts.length),
                      page: (_) => const AccountsScreen(),
                    ),
                    page(
                      SettingsPage.look,
                      Icons.palette_outlined,
                      l.settingsLookHint(mode),
                    ),
                    page(
                      SettingsPage.notifications,
                      Icons.notifications_outlined,
                      switch (push) {
                        null => null,
                        true => l.settingsPushOn,
                        false => l.settingsPushOff,
                      },
                    ),
                    SettingsRow(
                      key: const Key('settings.customize'),
                      icon: Icons.swipe_outlined,
                      title: l.customize,
                      hint: l.customizeHint,
                      page: (_) => const CustomizeScreen(),
                    ),
                    SettingsRow(
                      key: const Key('settings.signatures'),
                      icon: Icons.draw_outlined,
                      title: l.signatures,
                      hint: l.signaturesHint,
                      page: (_) => const SignaturesScreen(),
                    ),
                    const UndoSendPanel(),
                    const AwayTile(),
                    SettingsRow(
                      key: const Key('settings.rules'),
                      icon: Icons.filter_alt_outlined,
                      title: l.rules,
                      hint: l.rulesHint,
                      page: (_) => const RulesScreen(),
                    ),
                    SettingsRow(
                      key: const Key('settings.contacts'),
                      icon: Icons.contacts_outlined,
                      title: l.contactsTitle,
                      hint: l.contactsHint,
                      page: (_) => const ContactsScreen(),
                    ),
                    SettingsRow(
                      key: const Key('settings.calendar'),
                      icon: Icons.calendar_month_outlined,
                      title: l.calendarTitle,
                      hint: calendars.isEmpty
                          ? l.calendarHint
                          : l.settingsConnected(calendars.length),
                      page: (_) => const CalendarScreen(),
                      onBack: () => ref.invalidate(calendarsProvider),
                    ),
                  ],
                ),
                SettingsGroup(
                  title: l.settingsAdvanced,
                  rows: [
                    page(
                      SettingsPage.reading,
                      Icons.chrome_reader_mode_outlined,
                      l.settingsReadingHint,
                    ),
                    page(
                      SettingsPage.writing,
                      Icons.edit_outlined,
                      l.settingsWritingHint,
                    ),
                    page(
                      SettingsPage.inbox,
                      Icons.inbox_outlined,
                      l.settingsInboxHint,
                    ),
                    page(
                      SettingsPage.ai,
                      Icons.auto_awesome_outlined,
                      l.settingsAiHint,
                    ),
                    page(
                      SettingsPage.device,
                      hapticsSupported ? Icons.smartphone : Icons.devices,
                      device.isEmpty ? l.appearanceSync : device.join(' · '),
                    ),
                    page(
                      SettingsPage.about,
                      Icons.info_outline,
                      l.settingsAboutHint,
                    ),
                  ],
                ),
                const SizedBox(height: 16),
                Center(
                  child: FilledButton.tonalIcon(
                    key: const Key('settings.logout'),
                    onPressed: () => _signOut(context, ref),
                    icon: const Icon(Icons.logout),
                    label: Text(l.logout),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// Who is signed in; opens how they sign in and where.
class _Me extends StatelessWidget {
  const _Me(this.user);
  final Me user;

  @override
  Widget build(BuildContext context) {
    final name = user.displayName.isEmpty ? user.email : user.displayName;
    return ListTile(
      key: const Key('settings.page.signIn'),
      contentPadding: const EdgeInsets.fromLTRB(16, 6, 24, 6),
      leading: CircleAvatar(
        child: Text(name.isEmpty ? '?' : name[0].toUpperCase()),
      ),
      title: Text(name),
      subtitle: Text(context.l10n.settingsSignInHint),
      trailing: const Icon(Icons.chevron_right),
      onTap: () =>
          Navigator.of(context)
              .push(MaterialPageRoute<void>(builder: SettingsPage.signIn.open)),
    );
  }
}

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
