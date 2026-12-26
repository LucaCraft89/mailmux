import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../core/widgets/guide_link.dart';
import '../../core/widgets/page_column.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import 'google_client_file.dart';
import 'sso_panel.dart';
import '../../core/widgets/loading.dart';
import '../theme/theme_settings.dart';

final adminOAuthProvider = FutureProvider.autoDispose
    .family<OAuthAdminConfig, OAuthIdp>(
      (ref, idp) => ref.watch(apiProvider).adminOAuth(idp),
    );

/// Every provider this server is registered with: Google and Microsoft for
/// mail and calendars, and the one people sign in to Mailmux with.
class OAuthClientsTab extends ConsumerWidget {
  const OAuthClientsTab({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final t = Theme.of(context);
    final google = ref.watch(adminOAuthProvider(OAuthIdp.google)).value;
    final microsoft = ref.watch(adminOAuthProvider(OAuthIdp.microsoft)).value;
    final sso = ref.watch(adminSsoProvider).value;

    Widget title(String text) => Padding(
      padding: const EdgeInsets.fromLTRB(4, 16, 4, 8),
      child: Text(text, style: t.textTheme.titleSmall),
    );
    // [on] is null while it is unknown.
    Widget section(
      String id,
      String name,
      String what,
      bool? on,
      Widget panel,
    ) => Card.outlined(
      margin: const EdgeInsets.only(bottom: 8),
      clipBehavior: Clip.antiAlias,
      child: ExpansionTile(
        key: Key('admin.oauth.$id'),
        // What was typed stays when it is closed.
        maintainState: true,
        shape: const Border(),
        leading: Icon(
          on ?? false ? Icons.check_circle : Icons.radio_button_unchecked,
          color: on ?? false ? t.colorScheme.primary : null,
        ),
        title: Text(name),
        subtitle: Text(
          on == null ? what : '$what · ${on ? l.oauthSet : l.oauthNotSet}',
        ),
        childrenPadding: const EdgeInsets.fromLTRB(16, 8, 16, 16),
        children: [panel],
      ),
    );

    return PageColumn(
      maxWidth: 720,
      child: ListView(
        padding: const EdgeInsets.fromLTRB(16, 0, 16, 32),
        children: [
          title(l.oauthForMail),
          section(
            'google',
            'Google',
            l.oauthGoogleFor,
            google?.configured,
            const OAuthPanel(OAuthIdp.google),
          ),
          section(
            'microsoft',
            'Microsoft',
            l.oauthMicrosoftFor,
            microsoft?.configured,
            const OAuthPanel(OAuthIdp.microsoft),
          ),
          title(l.oauthForSignIn),
          section(
            'sso',
            l.ssoTitle,
            sso != null && sso.configured && sso.name.isNotEmpty
                ? sso.name
                : 'Authentik, Authelia, Keycloak',
            sso?.configured,
            const SsoPanel(),
          ),
        ],
      ),
    );
  }
}

/// Admin settings of one OAuth identity provider (Google or Microsoft).
class OAuthPanel extends ConsumerStatefulWidget {
  const OAuthPanel(this.idp, {super.key});
  final OAuthIdp idp;

  @override
  ConsumerState<OAuthPanel> createState() => _OAuthPanelState();
}

class _OAuthPanelState extends ConsumerState<OAuthPanel> {
  final _clientId = TextEditingController();
  final _secret = TextEditingController();
  final _tenant = TextEditingController();
  bool get _ms => widget.idp == OAuthIdp.microsoft;
  bool _loaded = false;
  bool _busy = false;

  /// The chosen file's client does not know this server's address yet.
  bool _redirectMissing = false;

  @override
  void dispose() {
    _clientId.dispose();
    _secret.dispose();
    _tenant.dispose();
    super.dispose();
  }

  /// Takes ID and secret from Google's file, and saves them.
  Future<void> _fromFile(String redirectUri) async {
    final l = context.l10n;
    final toasts = context.toasts;
    final bytes = await ref.read(googleClientPickerProvider)();
    if (bytes == null || !mounted) return;
    final GoogleClientFile file;
    try {
      file = GoogleClientFile.parse(bytes);
    } on FormatException catch (e) {
      toasts.error(
        e.message == 'not_web' ? l.googleFileNotWeb : l.googleFileWrong,
      );
      return;
    }
    _clientId.text = file.clientId;
    _secret.text = file.secret;
    setState(
      () => _redirectMissing =
          redirectUri.isNotEmpty && !file.redirectUris.contains(redirectUri),
    );
    await _save();
  }

  Future<void> _save() async {
    final l = context.l10n;
    setState(() => _busy = true);
    try {
      await ref
          .read(apiProvider)
          .adminSetOAuth(
            widget.idp,
            clientId: _clientId.text.trim(),
            clientSecret: _secret.text.trim(),
            tenant: _ms ? _tenant.text.trim() : null,
          );
      _secret.clear();
      ref.invalidate(adminOAuthProvider(widget.idp));
      if (mounted) {
        context.toasts.show(l.saved);
      }
    } on ApiException catch (e) {
      if (mounted) {
        context.toasts.error(describeError(l, e));
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final async = ref.watch(adminOAuthProvider(widget.idp));
    return async.when(
      loading: () => const Loading(),
      error: (e, _) => Center(
        child: Text(
          e is NotFoundException ? l.featureNotOnServer : describeError(l, e),
          textAlign: TextAlign.center,
        ),
      ),
      data: (cfg) {
        if (!_loaded) {
          _loaded = true;
          _clientId.text = cfg.clientId;
          _tenant.text = cfg.tenant ?? 'common';
        }
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(_ms ? l.microsoftRedirectHelp : l.googleRedirectHelp),
            const SizedBox(height: 8),
            Card.filled(
              child: ListTile(
                title: Text(l.redirectUri),
                subtitle: SelectableText(
                  cfg.redirectUri.isEmpty
                      ? l.redirectUriMissing
                      : cfg.redirectUri,
                  key: Key('admin.redirectUri.${widget.idp.slug}'),
                  style: CodeFont.of(context),
                ),
                trailing: cfg.redirectUri.isEmpty
                    ? null
                    : IconButton(
                        tooltip: l.copy,
                        icon: const Icon(Icons.copy),
                        onPressed: () => Clipboard.setData(
                          ClipboardData(text: cfg.redirectUri),
                        ),
                      ),
              ),
            ),
            if (_redirectMissing) ...[
              const SizedBox(height: 8),
              Card.filled(
                key: const Key('admin.google.redirectMissing'),
                color: Theme.of(context).colorScheme.errorContainer,
                child: Padding(
                  padding: const EdgeInsets.all(16),
                  child: Text(
                    l.googleFileRedirect,
                    style: TextStyle(
                      color: Theme.of(context).colorScheme.onErrorContainer,
                    ),
                  ),
                ),
              ),
            ],
            if (!_ms) ...[
              const SizedBox(height: 16),
              Align(
                alignment: Alignment.centerLeft,
                child: FilledButton.tonalIcon(
                  key: const Key('admin.google.file'),
                  onPressed: _busy ? null : () => _fromFile(cfg.redirectUri),
                  icon: const Icon(Icons.upload_file),
                  label: Text(l.googleFileButton),
                ),
              ),
              const SizedBox(height: 8),
              Text(l.googleFileHelp),
            ],
            const SizedBox(height: 16),
            TextField(
              controller: _clientId,
              decoration: InputDecoration(labelText: l.clientId),
            ),
            if (_ms) ...[
              const SizedBox(height: 12),
              TextField(
                controller: _tenant,
                decoration: InputDecoration(
                  labelText: l.tenant,
                  helperText: l.tenantHelp,
                ),
              ),
            ],
            const SizedBox(height: 12),
            TextField(
              controller: _secret,
              obscureText: true,
              decoration: InputDecoration(
                labelText: l.clientSecret,
                helperText: l.clientSecretHelp,
              ),
            ),
            const SizedBox(height: 16),
            Row(
              children: [
                GuideLink(_ms ? 'accounts/outlook' : 'accounts/gmail'),
                const Spacer(),
                FilledButton(
                  onPressed: _busy ? null : _save,
                  child: Text(l.save),
                ),
              ],
            ),
          ],
        );
      },
    );
  }
}
