import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';

/// What an entry says, and whether it is one to look at twice.
({IconData icon, String text, bool alert}) describeActivity(
  AppLocalizations l,
  ActivityEntry e,
) {
  ({IconData icon, String text, bool alert}) say(
    IconData icon,
    String text, [
    bool alert = false,
  ]) => (icon: icon, text: text, alert: alert);
  final device = e.detail['device'] as String? ?? l.actUnknownDevice;
  final account = e.account ?? l.actOther;
  final agent = e.agent ?? 'Mailmux';
  switch (e.action) {
    case 'login.success':
      return say(
        Icons.login,
        e.detail['recovery_code'] == true
            ? l.actLoginRecovery(device)
            : l.actLogin(device),
      );
    case 'login.failed':
      return say(Icons.gpp_maybe_outlined, l.actLoginFailed, true);
    case 'login.rate_limited':
      return say(Icons.gpp_maybe_outlined, l.actLoginBlocked, true);
    case 'login.totp_failed':
      return say(Icons.gpp_maybe_outlined, l.actLoginCode, true);
    case 'session.revoked':
      return say(Icons.logout, l.actSessionRevoked);
    case 'session.others_revoked':
      return say(Icons.logout, l.actSessionsRevoked);
    case 'password.changed':
      return say(Icons.password, l.actPassword);
    case 'password.set_by_admin':
      return say(Icons.password, l.actPasswordAdmin);
    case 'reauth.failed':
      return say(Icons.gpp_maybe_outlined, l.actReauthFailed, true);
    case 'totp.enabled':
      return say(Icons.verified_user_outlined, l.actTotpOn);
    case 'totp.disabled':
      return say(Icons.remove_moderator_outlined, l.actTotpOff);
    case 'totp.reset_by_admin':
      return say(Icons.remove_moderator_outlined, l.actTotpReset);
    case 'totp.recovery_codes_regenerated':
      return say(Icons.pin_outlined, l.actRecoveryNew);
    case 'totp.recovery_code_used':
      return say(Icons.pin_outlined, l.actRecoveryUsed);
    case 'passkey.added':
      return say(Icons.key, l.actPasskeyAdded('${e.detail['name'] ?? ''}'));
    case 'passkey.removed':
      return say(Icons.key_off, l.actPasskeyRemoved);
    case 'sso.linked':
      return say(Icons.link, l.actSsoOn);
    case 'sso.unlinked':
      return say(Icons.link_off, l.actSsoOff);
    case 'account.created' || 'account.oauth_connected':
      return say(Icons.alternate_email, l.actAccountAdded(account));
    case 'account.deleted':
      return say(Icons.alternate_email, l.actAccountRemoved);
    case 'account.needs_reauth':
      return say(Icons.sync_problem, l.actAccountReauth(account));
    case 'account.untrusted_certificate':
      return say(Icons.sync_problem, l.actAccountCert(account), true);
    case 'agent.created':
      return say(Icons.smart_toy_outlined, l.actAgentAdded(agent));
    case 'agent.updated':
      return say(Icons.smart_toy_outlined, l.actAgentChanged(agent));
    case 'agent.removed':
      return say(Icons.smart_toy_outlined, l.actAgentRemoved);
    case 'agent.token_reused':
      return say(Icons.smart_toy_outlined, l.actAgentReused, true);
    case 'mail.export':
      return say(Icons.download, l.actExport(account));
    case 'mail.sent':
      final n = e.detail['recipients'];
      return say(Icons.send_outlined, l.actSent(n is int ? n : 1));
    case 'mail.away_reply':
      return say(Icons.send_outlined, l.actAway);
    case 'provider.action_failed':
      return say(Icons.sync_problem, l.actRefused);
  }
  final dot = e.action.indexOf('.');
  final what = e.action.substring(dot + 1).replaceAll('_', ' ');
  if (const {
    'mcp',
    'chat',
  }.contains(e.action.substring(0, dot < 0 ? 0 : dot))) {
    return say(Icons.smart_toy_outlined, l.actAgentDid(agent, what));
  }
  // Mostly what an admin did; written down in English.
  return say(Icons.settings_outlined, e.action.replaceAll(RegExp('[._]'), ' '));
}

/// Sign-ins, changes and what assistants did.
class ActivityScreen extends ConsumerStatefulWidget {
  const ActivityScreen({super.key});

  @override
  ConsumerState<ActivityScreen> createState() => _ActivityScreenState();
}

class _ActivityScreenState extends ConsumerState<ActivityScreen> {
  String? _kind = 'security';
  var _entries = <ActivityEntry>[];
  bool _busy = false;
  bool _more = false;
  Object? _error;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    final kind = _kind;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final l = await ref
          .read(apiProvider)
          .activity(kind: kind, before: _entries.lastOrNull?.id);
      if (!mounted || kind != _kind) return;
      setState(() {
        _entries = [..._entries, ...l];
        _more = l.length >= 50;
        _busy = false;
      });
    } on ApiException catch (e) {
      if (!mounted || kind != _kind) return;
      setState(() {
        _error = e;
        _busy = false;
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final locale = Localizations.localeOf(context).toLanguageTag();
    // The same thing over and over, such as someone trying passwords, is
    // one line.
    final rows = <({ActivityEntry e, int times})>[];
    for (final e in _entries) {
      final last = rows.lastOrNull;
      if (last != null &&
          last.e.action == e.action &&
          last.e.ip == e.ip &&
          last.e.agent == e.agent &&
          last.e.account == e.account &&
          last.e.detail['device'] == e.detail['device'] &&
          e.action != 'mail.sent') {
        rows.last = (e: last.e, times: last.times + 1);
      } else {
        rows.add((e: e, times: 1));
      }
    }
    final error = _error;
    return Scaffold(
      appBar: AppBar(title: Text(l.activity)),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 760),
          child: ListView(
            padding: const EdgeInsets.only(bottom: 24),
            children: [
              Padding(
                padding: const EdgeInsets.fromLTRB(16, 8, 16, 8),
                child: SegmentedButton<String?>(
                  showSelectedIcon: false,
                  segments: [
                    for (final (k, name) in [
                      ('security', l.activitySecurity),
                      ('assistants', l.activityAssistants),
                      (null, l.activityAll),
                    ])
                      ButtonSegment(
                        value: k,
                        label: Text(name, maxLines: 1, softWrap: false),
                      ),
                  ],
                  selected: {_kind},
                  onSelectionChanged: (s) {
                    _kind = s.first;
                    _entries = [];
                    _more = false;
                    _load();
                  },
                ),
              ),
              for (final (:e, :times) in rows)
                () {
                  final d = describeActivity(l, e);
                  return ListTile(
                    key: Key('activity.${e.id}'),
                    leading: Icon(d.icon, color: d.alert ? cs.error : null),
                    title: Text(d.text),
                    subtitle: Text(
                      [
                        formatFullDate(e.at, locale: locale),
                        if (e.ip case final ip?) l.activityFrom(ip),
                        if (times > 1) l.activityTimes(times),
                      ].join(' · '),
                    ),
                  );
                }(),
              if (_busy)
                const Padding(
                  padding: EdgeInsets.all(24),
                  child: Center(child: LoadingIndicator()),
                )
              else if (error != null)
                Padding(
                  padding: const EdgeInsets.all(24),
                  child: Text(
                    error is NotFoundException
                        ? l.featureNotOnServer
                        : describeError(l, error),
                    textAlign: TextAlign.center,
                  ),
                )
              else if (rows.isEmpty)
                Padding(
                  padding: const EdgeInsets.all(24),
                  child: Text(l.activityNone, textAlign: TextAlign.center),
                )
              else if (_more)
                Center(
                  child: TextButton(
                    key: const Key('activity.more'),
                    onPressed: _load,
                    child: Text(l.showMore),
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }
}
