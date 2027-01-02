import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/home_widget/home_widget.dart';
import '../../core/haptics.dart';
import '../../core/offline/offline_cache.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_screen.dart';
import '../admin/admin_screen.dart';
import '../ai/ai.dart';
import '../auth/session_controller.dart';
import '../compose/saved_texts.dart';
import '../lock/app_lock.dart';
import '../mail/inbox_tabs.dart';
import '../mail/labels.dart';
import '../mail/mail_actions.dart';
import '../mail/newsletters.dart';
import '../mail/senders.dart';
import '../mail/storage.dart';
import '../mail/tabs.dart';
import '../theme/theme_screen.dart';
import 'activity_screen.dart';
import 'agents_screen.dart';
import 'ai_private_screen.dart';
import 'calendar_screen.dart';
import 'contacts_screen.dart';
import 'customize_screen.dart';
import 'push_settings.dart' show isAndroidApp;
import 'away_screen.dart';
import 'rules_screen.dart';
import 'settings_layout.dart';
import 'settings_pages.dart';
import 'signatures_screen.dart';
import 'tabs_screen.dart';
import 'pgp_keys.dart';

/// Something the settings search finds: a page to [open], or a place on [page]
/// or, without one, on the settings page itself: the first of [targets] that
/// is there.
class SettingsEntry {
  const SettingsEntry(
    this.title, {
    this.within,
    this.hint = '',
    this.words = '',
    this.page,
    this.targets = const [],
    this.open,
  });
  final String title;

  /// The section or page it is in.
  final String? within;
  final String hint;

  /// What else it is found by, such as the choices it offers.
  final String words;
  final SettingsPage? page;
  final List<String> targets;
  final WidgetBuilder? open;
}

/// The entries of [all] that have every word of [query], those with all of
/// them in the title first.
List<SettingsEntry> findSettings(List<SettingsEntry> all, String query) {
  final words = _fold(query).split(RegExp(r'\s+')).where((w) => w.isNotEmpty);
  if (words.isEmpty) return const [];
  bool has(String text) {
    final t = _fold(text);
    return words.every(t.contains);
  }

  final titles = all.where((e) => has(e.title)).toList();
  return [
    ...titles,
    ...all.where(
      (e) =>
          !titles.contains(e) &&
          has('${e.title} ${e.within ?? ''} ${e.hint} ${e.words}'),
    ),
  ];
}

String _fold(String s) {
  const from = 'àáâäèéêëìíîïòóôöùúûü’', to = "aaaaeeeeiiiioooouuuu'";
  final out = StringBuffer();
  for (final c in s.toLowerCase().split('')) {
    final i = from.indexOf(c);
    out.write(i < 0 ? c : to[i]);
  }
  return out.toString();
}

List<SettingsEntry> settingsEntries(AppLocalizations l, WidgetRef ref) {
  final look = l.appearance, more = l.themeTitle;
  final inbox = l.settingsInbox, ai = l.settingsAi;
  final admin = ref.watch(currentUserProvider)?.isAdmin ?? false;
  SettingsEntry theme(String title, {String hint = '', String words = ''}) =>
      SettingsEntry(
        title,
        within: more,
        hint: hint,
        words: words,
        open: (_) => const ThemeScreen(),
      );
  SettingsEntry custom(String title, String hint) => SettingsEntry(
    title,
    within: l.customize,
    hint: hint,
    open: (_) => const CustomizeScreen(),
  );
  return [
    // What some of the pages were called before.
    SettingsEntry(look, words: 'appearance theme', page: SettingsPage.look),
    SettingsEntry(
      l.settingsSignIn,
      words: l.security,
      page: SettingsPage.signIn,
    ),
    SettingsEntry(
      l.settingsReading,
      hint: l.settingsReadingHint,
      page: SettingsPage.reading,
    ),
    SettingsEntry(
      l.settingsWriting,
      hint: l.settingsWritingHint,
      page: SettingsPage.writing,
    ),
    SettingsEntry(inbox, hint: l.settingsInboxHint, page: SettingsPage.inbox),
    SettingsEntry(ai, hint: l.settingsAiHint, page: SettingsPage.ai),
    SettingsEntry(l.thisDevice, page: SettingsPage.device),
    SettingsEntry(
      l.themeMode,
      within: l.appearance,
      page: SettingsPage.look,
      words: '${l.themeLight} ${l.themeDark} ${l.themeSystem}',
      targets: const ['theme.mode'],
    ),
    SettingsEntry(
      l.seedColor,
      within: l.appearance,
      page: SettingsPage.look,
      targets: const ['theme.seed'],
    ),
    theme(more, hint: l.themeMoreHint),
    theme(
      l.themeContrast,
      words: '${l.contrastStandard} ${l.contrastMedium} ${l.contrastHigh}',
    ),
    theme(l.themeBlack, hint: l.themeBlackHint),
    theme(l.themeCorners, words: '${l.cornersSquare} ${l.cornersRound}'),
    theme(l.themeBackground, hint: l.themeBackgroundHint),
    theme(l.themeFont, hint: l.themeFontHint),
    theme(l.textSize, hint: l.textSizeHint),
    theme(l.themeShare, hint: l.themeShareHint),
    SettingsEntry(
      l.density,
      within: l.appearance,
      page: SettingsPage.look,
      words: '${l.densityComfortable} ${l.densityStandard} ${l.densityCompact}',
      targets: const ['layout.density'],
    ),
    SettingsEntry(
      l.readingPane,
      within: l.settingsReading,
      page: SettingsPage.reading,
      hint: l.readingPaneHint,
      targets: const ['layout.readingPane'],
    ),
    SettingsEntry(
      l.afterAction,
      within: l.settingsReading,
      page: SettingsPage.reading,
      hint: l.afterActionHint,
      words: '${l.afterNext} ${l.afterPrevious}',
      targets: const ['settings.afterAction'],
    ),
    SettingsEntry(
      l.darkMail,
      within: l.settingsReading,
      page: SettingsPage.reading,
      hint: l.darkMailHint,
      targets: const ['settings.darkMail'],
    ),
    SettingsEntry(
      l.wideMail,
      within: l.settingsReading,
      page: SettingsPage.reading,
      hint: l.wideMailHint,
      targets: const ['settings.wideMail'],
    ),
    SettingsEntry(
      l.filePills,
      within: l.settingsReading,
      page: SettingsPage.reading,
      hint: l.filePillsHint,
      targets: const ['settings.filePills'],
    ),
    SettingsEntry(
      l.askImages,
      within: l.settingsReading,
      page: SettingsPage.reading,
      hint: l.askImagesHint,
      words: l.showImages,
      targets: const ['settings.askImages'],
    ),
    SettingsEntry(
      l.inboxTabs,
      within: l.settingsInbox,
      page: SettingsPage.inbox,
      hint: l.inboxTabsHint,
      targets: const ['settings.inboxTabs'],
    ),
    if (ref.watch(canMoveToTabProvider))
      SettingsEntry(
        l.tabsManage,
        within: inbox,
        hint: l.tabsManageHint,
        open: (_) => const TabsScreen(),
      ),
    SettingsEntry(
      l.expressiveStyle,
      within: l.appearance,
      page: SettingsPage.look,
      hint: l.expressiveStyleHint,
      targets: const ['settings.expressive'],
    ),
    if (ref.watch(canAddHomeWidgetProvider).value ?? false)
      SettingsEntry(
        l.homeWidget,
        within: l.thisDevice,
        page: SettingsPage.device,
        hint: l.homeWidgetHint,
        words: 'widget',
        targets: const ['home_widget.add'],
      ),
    if (ref.watch(screenLockProvider).value != null)
      SettingsEntry(
        l.appLock,
        within: l.thisDevice,
        page: SettingsPage.device,
        hint: l.appLockHint,
        words: 'pin',
        targets: const ['appLock.switch'],
      ),
    if (hapticsSupported)
      SettingsEntry(
        l.hapticFeedback,
        within: l.thisDevice,
        page: SettingsPage.device,
        hint: l.hapticFeedbackHint,
        targets: const ['haptics.switch'],
      ),
    SettingsEntry(
      l.appearanceSync,
      within: l.thisDevice,
      page: SettingsPage.device,
      hint: l.appearanceSyncHint,
      targets: const ['theme.sync'],
    ),
    SettingsEntry(
      l.settingsAccounts,
      words: 'imap smtp pop3 gmail outlook',
      open: (_) => const AccountsScreen(),
    ),
    SettingsEntry(
      l.customize,
      hint: l.customizeHint,
      words: 'customize',
      open: (_) => const CustomizeScreen(),
    ),
    custom(l.swipeActions, l.swipeHint),
    custom(l.hoverActions, l.hoverHint(maxHoverActions)),
    custom(l.toolbarActions, l.toolbarHint),
    custom(l.marks, l.marksHint),
    custom(l.navigationList, l.navigationHint),
    SettingsEntry(l.rules, hint: l.rulesHint, open: (_) => const RulesScreen()),
    SettingsEntry(
      l.contactsTitle,
      hint: l.contactsHint,
      open: (_) => const ContactsScreen(),
    ),
    SettingsEntry(
      l.awayTitle,
      hint: l.awayIntro,
      open: (_) => const AwayScreen(),
    ),
    SettingsEntry(
      l.calendarTitle,
      words: 'caldav google nextcloud icloud',
      open: (_) => const CalendarScreen(),
    ),
    SettingsEntry(
      l.newsletters,
      within: inbox,
      hint: l.newslettersHint,
      open: (_) => const NewslettersScreen(),
    ),
    SettingsEntry(
      l.storage,
      within: inbox,
      hint: l.storageSettingHint,
      open: (_) => const StorageScreen(),
    ),
    SettingsEntry(
      l.sendersTitle,
      within: inbox,
      hint: l.sendersHint,
      open: (_) => const SendersScreen(),
    ),
    SettingsEntry(
      l.labelsManage,
      within: inbox,
      hint: l.labelsManageHint,
      open: (_) => const LabelsScreen(),
    ),
    SettingsEntry(
      l.agentsTitle,
      within: ai,
      hint: l.agentsHint,
      words: 'mcp',
      open: (_) => const AgentsScreen(),
    ),
    SettingsEntry(
      l.aiPrivateTitle,
      within: ai,
      hint: l.aiPrivateHint,
      open: (_) => const AiPrivateScreen(),
    ),
    if (ref.watch(aiStatusProvider).value != null)
      SettingsEntry(
        l.aiShow,
        within: l.settingsAi,
        page: SettingsPage.ai,
        hint: l.aiShowHint,
        targets: const ['settings.ai'],
      ),
    SettingsEntry(
      l.undoSend,
      hint: l.undoSendHint,
      targets: const ['settings.undoSend'],
    ),
    SettingsEntry(
      l.defaultFormat,
      within: l.settingsWriting,
      page: SettingsPage.writing,
      hint: l.defaultFormatHint,
      targets: const ['settings.defaultFormat'],
    ),
    SettingsEntry(
      l.signatures,
      hint: l.signaturesHint,
      open: (_) => const SignaturesScreen(),
    ),
    SettingsEntry(
      l.pgpTitle,
      within: l.security,
      hint: l.pgpHint,
      words: 'openpgp gpg key',
      open: (_) => const PgpKeysScreen(),
    ),
    SettingsEntry(
      l.savedTexts,
      within: l.settingsWriting,
      hint: l.savedTextsHint,
      open: (_) => const SavedTextsScreen(),
    ),
    SettingsEntry(
      l.notifications,
      hint: isAndroidApp ? l.pushThisPhoneHint : l.pushThisDeviceHint,
      words: '${l.pushThisDevice} ${l.quietHours} push ntfy unifiedpush',
      page: SettingsPage.notifications,
    ),
    if (ref.watch(tabsProvider).value?.quiet != null)
      SettingsEntry(
        l.noticePerTab,
        within: l.notifications,
        words: [
          l.noticeTabs,
          l.noticeAccounts,
          l.noticeRules,
          for (final c in inboxCategories) categoryLabel(l, c),
        ].join(' '),
        page: SettingsPage.notifications,
        targets: const ['section.tabNotices'],
      ),
    if (ref.watch(offlineStoreProvider) != null)
      SettingsEntry(
        l.offlineKeep,
        within: l.thisDevice,
        page: SettingsPage.device,
        hint: l.offlineKeepHint,
        targets: const ['offline.toggle'],
      ),
    SettingsEntry(
      l.passwordChange,
      within: l.settingsSignIn,
      page: SettingsPage.signIn,
      targets: const ['password.change', 'section.security'],
    ),
    SettingsEntry(
      l.passkeysTitle,
      within: l.settingsSignIn,
      page: SettingsPage.signIn,
      targets: const ['passkey.add', 'section.security'],
    ),
    SettingsEntry(
      l.totpTitle,
      within: l.settingsSignIn,
      page: SettingsPage.signIn,
      words: '2fa totp',
      targets: const ['totp.enable', 'totp.newCodes', 'section.security'],
    ),
    SettingsEntry(
      l.sessions,
      within: l.settingsSignIn,
      page: SettingsPage.signIn,
      words: l.sessionsRevokeOthers,
      targets: const ['section.sessions'],
    ),
    SettingsEntry(
      l.activity,
      within: l.sessions,
      hint: l.activityHint,
      open: (_) => const ActivityScreen(),
    ),
    SettingsEntry(l.logout, targets: const ['settings.logout']),
    SettingsEntry(
      l.about,
      words: '${l.aboutSource} ${l.aboutLibraries}',
      page: SettingsPage.about,
    ),
    if (admin)
      for (final (tab, title, words) in [
        (0, l.users, l.createUser),
        (1, l.oauthClients, 'gmail google outlook microsoft sso oidc'),
        (2, l.aiTitle, ''),
        (3, l.backups, ''),
        (4, l.updates, 'version'),
      ])
        SettingsEntry(
          title,
          within: l.admin,
          words: words,
          open: (_) => AdminScreen(tab: tab),
        ),
  ];
}

/// [child], the settings, below a field that searches them.
class SettingsSearch extends ConsumerStatefulWidget {
  const SettingsSearch({super.key, required this.child});
  final Widget child;

  @override
  ConsumerState<SettingsSearch> createState() => _SettingsSearchState();
}

class _SettingsSearchState extends ConsumerState<SettingsSearch> {
  final _query = TextEditingController();
  final _focus = FocusNode();
  final _scroll = GlobalKey<SettingsScrollState>();

  @override
  void dispose() {
    _query.dispose();
    _focus.dispose();
    super.dispose();
  }

  void _clear() => setState(_query.clear);

  void _open(SettingsEntry e) {
    _focus.unfocus();
    final page = switch (e.page) {
      final p? => (_) => SettingsPageScreen(p, targets: e.targets),
      null => e.open,
    };
    if (page != null) {
      Navigator.of(context).push(MaterialPageRoute<void>(builder: page));
      return;
    }
    _clear();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      // The result that was tapped is gone, and the field got the focus back.
      _focus.unfocus();
      _scroll.currentState?.show(e.targets);
    });
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final searching = _query.text.trim().isNotEmpty;
    final all = settingsEntries(l, ref);
    final found = findSettings(all, _query.text);
    return PopScope(
      canPop: _query.text.isEmpty,
      onPopInvokedWithResult: (popped, _) {
        if (!popped) _clear();
      },
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 4, 16, 8),
            child: SearchBar(
              key: const Key('settings.search'),
              controller: _query,
              focusNode: _focus,
              elevation: const WidgetStatePropertyAll(0),
              hintText: l.settingsSearch,
              leading: const Padding(
                padding: EdgeInsets.only(left: 8),
                child: Icon(Icons.search),
              ),
              trailing: [
                if (_query.text.isNotEmpty)
                  IconButton(
                    key: const Key('settings.search.clear'),
                    tooltip: l.clearSearch,
                    icon: const Icon(Icons.close),
                    onPressed: _clear,
                  ),
              ],
              onChanged: (_) => setState(() {}),
              onSubmitted: (q) {
                final first = findSettings(all, q);
                if (first.isNotEmpty) _open(first.first);
              },
            ),
          ),
          Expanded(
            child: Stack(
              fit: StackFit.expand,
              children: [
                Offstage(
                  offstage: searching,
                  child: SettingsScroll(key: _scroll, child: widget.child),
                ),
                if (searching)
                  found.isEmpty
                      ? Align(
                          alignment: Alignment.topCenter,
                          child: Padding(
                            padding: const EdgeInsets.all(32),
                            child: Text(
                              l.settingsSearchNone,
                              key: const Key('settings.search.none'),
                            ),
                          ),
                        )
                      : ListView(
                          padding: const EdgeInsets.only(bottom: 16),
                          children: [
                            for (final (i, e) in found.indexed)
                              ListTile(
                                key: Key('settings.found.$i'),
                                title: Text(e.title),
                                subtitle: e.within == null && e.hint.isEmpty
                                    ? null
                                    : Text(
                                        [
                                          ?e.within,
                                          if (e.hint.isNotEmpty) e.hint,
                                        ].join(' · '),
                                        maxLines: 2,
                                        overflow: TextOverflow.ellipsis,
                                      ),
                                trailing: e.open == null && e.page == null
                                    ? null
                                    : const Icon(Icons.chevron_right),
                                onTap: () => _open(e),
                              ),
                          ],
                        ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}
