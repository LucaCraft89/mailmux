import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../core/widgets/banner_colors.dart';
import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import 'accounts_controller.dart';
import 'accounts_screen.dart';
import 'add_account_screen.dart';

/// The sign-in an OAuth account uses, or null for password accounts.
OAuthIdp? idpFor(String provider) => switch (provider) {
  'gmail' => OAuthIdp.google,
  'graph' => OAuthIdp.microsoft,
  _ => null,
};

/// Opens the provider's consent page in the browser. With [loginHint] (when
/// reconnecting) the provider preselects that account. False: it did not open.
Future<bool> connectOAuth(
  BuildContext context,
  WidgetRef ref,
  OAuthIdp idp, {
  String? loginHint,
}) async {
  final l = context.l10n;
  final toasts = context.toasts;
  try {
    final url = await ref
        .read(apiProvider)
        .startOAuth(idp, loginHint: loginHint);
    final ok = await launchUrl(url, mode: LaunchMode.externalApplication);
    if (!ok) {
      toasts.error(l.errorUnexpected);
      return false;
    }
    toasts.show(
      idp == OAuthIdp.google
          ? l.gmailContinueInBrowser
          : l.outlookContinueInBrowser,
      icon: Icons.open_in_browser,
      duration: const Duration(seconds: 8),
    );
    return true;
  } on ApiException catch (e) {
    toasts.error(describeError(l, e));
    return false;
  }
}

/// Reconnect [account]: the consent page again for OAuth accounts, the
/// credentials form for password accounts.
Future<void> reconnectAccount(
  BuildContext context,
  WidgetRef ref,
  Account account,
) async {
  final idp = idpFor(account.provider);
  if (idp != null) {
    await connectOAuth(context, ref, idp, loginHint: account.email);
    return;
  }
  await Navigator.of(context).push(
    MaterialPageRoute<void>(
      builder: (_) => AddAccountScreen(reauthFor: account),
    ),
  );
}

/// Accounts whose "Reconnect" banner the user put off in this session.
final reauthSnoozedProvider = NotifierProvider<_PutOff, Set<String>>(
  _PutOff.new,
);

class _PutOff extends Notifier<Set<String>> {
  @override
  Set<String> build() => const {};
  void add(Iterable<String> ids) => state = {...state, ...ids};
}

/// "An account needs to be reconnected" above the panes, until it is or
/// the user puts it off for this session. Mail stays readable meanwhile.
class ReauthBanner extends ConsumerWidget {
  const ReauthBanner({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final putOff = ref.watch(reauthSnoozedProvider);
    final broken = [
      for (final a in ref.watch(accountsProvider).value ?? const <Account>[])
        if (a.status == AccountStatus.needsReauth && !putOff.contains(a.id)) a,
    ];
    MaterialBanner? banner;
    if (broken.isNotEmpty) {
      final one = broken.length == 1 ? broken.single : null;
      banner = MaterialBanner(
        key: const Key('banner.reauth'),
        backgroundColor: cs.errorContainer,
        leading: Icon(Icons.key_off, color: cs.onErrorContainer),
        content: Text(
          one != null
              ? l.bannerReauthOne(one.email)
              : l.bannerReauthMany(broken.length),
          style: TextStyle(color: cs.onErrorContainer),
        ),
        actions: [
          TextButton(
            key: const Key('banner.reauth.later'),
            onPressed: () => ref
                .read(reauthSnoozedProvider.notifier)
                .add(broken.map((a) => a.id)),
            child: Text(l.later),
          ),
          FilledButton.tonal(
            key: const Key('banner.reauth.fix'),
            onPressed: () => one != null
                ? reconnectAccount(context, ref, one)
                : Navigator.of(context).push(
                    MaterialPageRoute<void>(
                      builder: (_) => const AccountsScreen(),
                    ),
                  ),
            child: Text(one != null ? l.reconnect : l.manageAccounts),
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
