import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';

final adminSsoProvider = FutureProvider.autoDispose<SsoAdminConfig>(
  (ref) => ref.watch(apiProvider).adminSso(),
);

/// Admin settings of the identity provider users can sign in through.
class SsoTab extends ConsumerStatefulWidget {
  const SsoTab({super.key});

  @override
  ConsumerState<SsoTab> createState() => _SsoTabState();
}

class _SsoTabState extends ConsumerState<SsoTab> {
  final _name = TextEditingController();
  final _issuer = TextEditingController();
  final _clientId = TextEditingController();
  final _secret = TextEditingController();
  bool _loaded = false;
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    for (final c in [_name, _issuer, _clientId, _secret]) {
      c.dispose();
    }
    super.dispose();
  }

  Future<void> _run(Future<void> Function() change, String done) async {
    final l = context.l10n;
    final toasts = context.toasts;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await change();
      _secret.clear();
      ref.invalidate(adminSsoProvider);
      toasts.show(done);
    } on BadRequestException catch (e) {
      const provider = 'sso_provider: ';
      if (mounted) {
        setState(
          () => _error = e.message.startsWith(provider)
              ? l.ssoProviderError(e.message.substring(provider.length))
              : e.message,
        );
      }
    } on ApiException catch (e) {
      if (mounted) setState(() => _error = describeError(l, e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    return ref
        .watch(adminSsoProvider)
        .when(
          loading: () => const Center(child: LoadingIndicator()),
          error: (e, _) => Center(
            child: Text(
              e is NotFoundException
                  ? l.featureNotOnServer
                  : describeError(l, e),
              textAlign: TextAlign.center,
            ),
          ),
          data: (cfg) {
            if (!_loaded) {
              _loaded = true;
              _name.text = cfg.name;
              _issuer.text = cfg.issuer;
              _clientId.text = cfg.clientId;
            }
            final uri = cfg.redirectUri;
            const gap = SizedBox(height: 12);
            return Center(
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 720),
                child: ListView(
                  padding: const EdgeInsets.all(16),
                  children: [
                    Text(l.ssoAdminIntro),
                    gap,
                    Card.filled(
                      child: ListTile(
                        title: Text(l.redirectUri),
                        subtitle: SelectableText(
                          uri.isEmpty ? l.redirectUriMissing : uri,
                          style: const TextStyle(fontFamily: 'monospace'),
                        ),
                        trailing: uri.isEmpty
                            ? null
                            : IconButton(
                                tooltip: l.copy,
                                icon: const Icon(Icons.copy),
                                onPressed: () =>
                                    Clipboard.setData(ClipboardData(text: uri)),
                              ),
                      ),
                    ),
                    gap,
                    TextField(
                      key: const Key('admin.sso.name'),
                      controller: _name,
                      maxLength: 60,
                      decoration: InputDecoration(
                        labelText: l.ssoProviderName,
                        hintText: 'Authentik',
                        counterText: '',
                      ),
                    ),
                    gap,
                    TextField(
                      key: const Key('admin.sso.issuer'),
                      controller: _issuer,
                      keyboardType: TextInputType.url,
                      decoration: InputDecoration(
                        labelText: l.ssoIssuer,
                        hintText: 'https://auth.example.com/',
                        helperText: l.ssoIssuerHelp,
                        helperMaxLines: 3,
                      ),
                    ),
                    gap,
                    TextField(
                      key: const Key('admin.sso.clientId'),
                      controller: _clientId,
                      decoration: InputDecoration(labelText: l.clientId),
                    ),
                    gap,
                    TextField(
                      key: const Key('admin.sso.secret'),
                      controller: _secret,
                      obscureText: true,
                      decoration: InputDecoration(
                        labelText: l.clientSecret,
                        helperText: cfg.configured
                            ? l.ssoSecretKeep
                            : l.clientSecretHelp,
                      ),
                    ),
                    if (_error case final e?) ...[
                      gap,
                      Text(
                        e,
                        key: const Key('admin.sso.error'),
                        style: TextStyle(color: cs.error),
                      ),
                    ],
                    const SizedBox(height: 16),
                    Row(
                      mainAxisAlignment: MainAxisAlignment.end,
                      spacing: 8,
                      children: [
                        if (cfg.configured)
                          TextButton(
                            key: const Key('admin.sso.off'),
                            onPressed: _busy
                                ? null
                                : () => _run(() async {
                                    await ref
                                        .read(apiProvider)
                                        .adminRemoveSso();
                                    _loaded = false;
                                  }, l.ssoOffDone),
                            child: Text(l.ssoOff),
                          ),
                        FilledButton(
                          key: const Key('admin.sso.save'),
                          onPressed: _busy
                              ? null
                              : () => _run(
                                  () => ref
                                      .read(apiProvider)
                                      .adminSetSso(
                                        name: _name.text.trim(),
                                        issuer: _issuer.text.trim(),
                                        clientId: _clientId.text.trim(),
                                        clientSecret: _secret.text.trim(),
                                      ),
                                  l.saved,
                                ),
                          child: Text(l.save),
                        ),
                      ],
                    ),
                  ],
                ),
              ),
            );
          },
        );
  }
}
