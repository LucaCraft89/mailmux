import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import 'address_marks.dart';
import '../auth/session_controller.dart';
import '../mail/look_for_mail.dart';
import '../settings/calendar_screen.dart';
import 'account_groups.dart';
import 'accounts_controller.dart';
import 'add_account_screen.dart';
import 'aliases.dart';
import 'export_mail.dart';
import 'folders.dart';
import 'import_line.dart';
import 'import_mail.dart';
import 'reconnect.dart';
import 'spam_filter.dart';
import '../../core/toast/toast.dart';
import '../../core/widgets/page_column.dart';
import '../../core/widgets/loading.dart';

final oauthConfiguredProvider = FutureProvider.autoDispose
    .family<bool, OAuthIdp>((ref, idp) async {
      try {
        return await ref.watch(apiProvider).oauthConfigured(idp);
      } on ApiException {
        return false;
      }
    });

class AccountsScreen extends ConsumerStatefulWidget {
  const AccountsScreen({super.key});

  @override
  ConsumerState<AccountsScreen> createState() => _AccountsScreenState();
}

class _AccountsScreenState extends ConsumerState<AccountsScreen> {
  @override
  void initState() {
    super.initState();
    // When mail last came, and what did not, is not told as it changes.
    if (ref.read(accountsProvider).hasValue) {
      unawaited(
        Future(() {
          if (mounted) ref.read(accountsProvider.notifier).lookAgain();
        }),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final async = ref.watch(accountsProvider);
    final google =
        ref.watch(oauthConfiguredProvider(OAuthIdp.google)).value ?? false;
    final microsoft =
        ref.watch(oauthConfiguredProvider(OAuthIdp.microsoft)).value ?? false;

    return Scaffold(
      appBar: AppBar(
        title: Text(l.accounts),
        actions: [
          IconButton(
            tooltip: l.refresh,
            icon: const Icon(Icons.refresh),
            onPressed: () => ref.read(accountsProvider.notifier).refresh(),
          ),
        ],
      ),
      body: async.when(
        loading: () => const Loading(),
        error: (e, _) => Center(child: Text(describeError(l, e))),
        data: (accounts) => PageColumn(
          maxWidth: 800,
          child: ListView(
            padding: const EdgeInsets.all(16),
            children: [
              if (accounts.isEmpty)
                Padding(
                  padding: const EdgeInsets.symmetric(vertical: 32),
                  child: Text(l.accountsEmpty, textAlign: TextAlign.center),
                ),
              for (final a in accounts) _AccountCard(account: a),
              const SizedBox(height: 16),
              Wrap(
                spacing: 12,
                runSpacing: 12,
                alignment: WrapAlignment.center,
                children: [
                  FilledButton.icon(
                    key: const Key('accounts.addImap'),
                    onPressed: () => Navigator.of(context).push(
                      MaterialPageRoute<void>(
                        builder: (_) => const AddAccountScreen(),
                      ),
                    ),
                    icon: const Icon(Icons.add),
                    label: Text(l.addImapAccount),
                  ),
                  if (google)
                    FilledButton.tonalIcon(
                      key: const Key('accounts.addGmail'),
                      onPressed: () =>
                          connectOAuth(context, ref, OAuthIdp.google),
                      icon: const Icon(Icons.mail_outline),
                      label: Text(l.addGmailAccount),
                    ),
                  if (microsoft)
                    FilledButton.tonalIcon(
                      key: const Key('accounts.addOutlook'),
                      onPressed: () =>
                          connectOAuth(context, ref, OAuthIdp.microsoft),
                      icon: const Icon(Icons.business_center_outlined),
                      label: Text(l.addOutlookAccount),
                    ),
                ],
              ),
              if (accounts.length >= 2 ||
                  accounts.any((a) => a.aliases.isNotEmpty) ||
                  (ref.watch(accountGroupsProvider).value?.isNotEmpty ?? false))
                AccountGroupsSection(accounts: accounts),
              const Padding(
                padding: EdgeInsets.only(top: 16),
                child: CalendarTile(key: Key('accounts.calendar')),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _AccountCard extends ConsumerWidget {
  const _AccountCard({required this.account});
  final Account account;

  String _status(AppLocalizations l) => switch (account.status) {
    AccountStatus.active => l.statusActive,
    AccountStatus.needsReauth => l.statusNeedsReauth,
    AccountStatus.degraded => l.statusDegraded,
    AccountStatus.disabled => l.statusDisabled,
    AccountStatus.unknown => l.statusUnknown,
  };

  Future<void> _delete(BuildContext context, WidgetRef ref) async {
    final l = context.l10n;
    var waiting = 0;
    var rules = 0;
    try {
      final letters = await ref.read(apiProvider).outbox();
      waiting = letters.where((m) => m.accountId == account.id).length;
      final all = await ref.read(apiProvider).rules();
      rules = all.where((r) => r.accountId == account.id).length;
    } on ApiException {
      // Not known: no reason not to remove the account.
    }
    if (!context.mounted) return;
    final pop3 = account.provider == 'pop3';
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        scrollable: true,
        icon: const Icon(Icons.delete_outline),
        title: Text(l.deleteAccountTitle),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              pop3
                  ? l.deleteAccountPop3(account.email)
                  : l.deleteAccountBody(account.email),
            ),
            if (waiting > 0)
              Padding(
                padding: const EdgeInsets.only(top: 16),
                child: Text(
                  l.deleteAccountWaiting(waiting),
                  key: const Key('account.delete.waiting'),
                  style: TextStyle(color: Theme.of(ctx).colorScheme.error),
                ),
              ),
            if (rules > 0)
              Padding(
                padding: const EdgeInsets.only(top: 16),
                child: Text(
                  l.deleteAccountRules(rules),
                  key: const Key('account.delete.rules'),
                ),
              ),
          ],
        ),
        actions: [
          if (pop3)
            TextButton(
              key: const Key('account.delete.export'),
              onPressed: () {
                Navigator.pop(ctx, false);
                exportMail(context, account);
              },
              child: Text(l.exportMail),
            ),
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(l.cancel),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(l.delete),
          ),
        ],
      ),
    );
    if (ok != true || !context.mounted) return;
    try {
      await ref.read(apiProvider).deleteAccount(account.id);
      await ref.read(accountsProvider.notifier).refresh();
    } on ApiException catch (e) {
      if (context.mounted) {
        context.toasts.error(describeError(l, e));
      }
    }
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final reauth = account.status == AccountStatus.needsReauth;
    final locale = Localizations.localeOf(context).toLanguageTag();
    final p = account.importProgress;

    return Card(
      key: Key('account.${account.id}'),
      color: reauth ? cs.errorContainer : null,
      margin: const EdgeInsets.symmetric(vertical: 6),
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                CircleAvatar(
                  backgroundColor: ref.watch(addressColorsProvider).of(account),
                  radius: 8,
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        account.label,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: Theme.of(context).textTheme.titleMedium,
                      ),
                      Text(
                        [
                          if (account.label != account.email) account.email,
                          account.provider.toUpperCase(),
                        ].join(' · '),
                        style: Theme.of(context).textTheme.bodySmall,
                      ),
                    ],
                  ),
                ),
                // On a phone the address needs the room.
                if (account.status == AccountStatus.active &&
                    MediaQuery.sizeOf(context).width < 500)
                  Tooltip(
                    message: _status(l),
                    child: Icon(Icons.check_circle_outline, color: cs.primary),
                  )
                else
                  Chip(
                    avatar: Icon(
                      reauth
                          ? Icons.key_off
                          : account.status == AccountStatus.active
                          ? Icons.check_circle_outline
                          : Icons.warning_amber,
                      size: 18,
                    ),
                    label: Text(_status(l)),
                  ),
                PopupMenuButton<String>(
                  tooltip: l.moreActions,
                  onSelected: (v) {
                    switch (v) {
                      case 'sync':
                        syncAccountNow(context, ref, account);
                      case 'reauth':
                        reconnectAccount(context, ref, account);
                      case 'aliases':
                        editAliases(context, account);
                      case 'folders':
                        Navigator.of(context).push(
                          MaterialPageRoute<void>(
                            builder: (_) => FoldersScreen(account),
                          ),
                        );
                      case 'import':
                        importMail(context, account);
                      case 'export':
                        exportMail(context, account);
                      case 'delete':
                        _delete(context, ref);
                    }
                  },
                  itemBuilder: (_) => [
                    PopupMenuItem(value: 'sync', child: Text(l.syncNow)),
                    PopupMenuItem(
                      value: 'reauth',
                      child: Text(
                        idpFor(account.provider) != null
                            ? l.reconnect
                            : l.updateCredentials,
                      ),
                    ),
                    PopupMenuItem(value: 'aliases', child: Text(l.aliases)),
                    if (hasFolders(account))
                      PopupMenuItem(value: 'folders', child: Text(l.folders)),
                    PopupMenuItem(value: 'import', child: Text(l.importMail)),
                    PopupMenuItem(value: 'export', child: Text(l.exportMail)),
                    PopupMenuItem(value: 'delete', child: Text(l.delete)),
                  ],
                ),
              ],
            ),
            if (reauth) ...[
              const SizedBox(height: 8),
              Text(l.reauthHint, style: TextStyle(color: cs.onErrorContainer)),
              const SizedBox(height: 8),
              FilledButton(
                key: Key('account.${account.id}.reconnect'),
                onPressed: () => reconnectAccount(context, ref, account),
                child: Text(
                  idpFor(account.provider) != null
                      ? l.reconnect
                      : l.updateCredentials,
                ),
              ),
            ],
            if (account.statusDetail != null &&
                account.statusDetail!.isNotEmpty) ...[
              const SizedBox(height: 4),
              Text(
                account.statusDetail!,
                style: Theme.of(context).textTheme.bodySmall,
              ),
            ],
            if (!account.importDone) ...[
              const SizedBox(height: 12),
              Text(
                importText(l, p, ref.watch(importLeftProvider)[account.id]),
                style: Theme.of(context).textTheme.bodySmall,
              ),
              const SizedBox(height: 4),
              LinearProgressIndicator(value: p.fraction),
            ] else if (account.lastSyncAt != null) ...[
              const SizedBox(height: 8),
              Text(
                l.lastSync(formatFullDate(account.lastSyncAt, locale: locale)),
                style: Theme.of(context).textTheme.bodySmall,
              ),
            ],
            for (final note in [
              if (account.missingMessages > 0)
                l.missingMessages(account.missingMessages),
              if (account.missingFolders.isNotEmpty)
                l.missingFolders(account.missingFolders.join(', ')),
            ])
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Icon(Icons.info_outline, size: 16, color: cs.tertiary),
                    const SizedBox(width: 8),
                    Expanded(
                      child: Text(
                        note,
                        style: Theme.of(context).textTheme.bodySmall,
                      ),
                    ),
                  ],
                ),
              ),
            if (account.aliases.isNotEmpty)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Text(
                  l.aliasesAlso(account.aliases.join(', ')),
                  style: Theme.of(context).textTheme.bodySmall,
                ),
              ),
            SpamFilterTile(account: account),
          ],
        ),
      ),
    );
  }
}
