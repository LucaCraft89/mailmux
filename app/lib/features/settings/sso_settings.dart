import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/sso/sso.dart';
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';

final ssoStatusProvider = FutureProvider.autoDispose<SsoStatus>(
  (ref) => ref.watch(apiProvider).sso(),
);

/// Settings → Security: the account at the identity provider that can sign
/// in. Nothing when the server has no provider.
class SsoPanel extends ConsumerWidget {
  const SsoPanel({super.key});

  Future<void> _unlink(BuildContext context, WidgetRef ref, String name) async {
    final l = context.l10n;
    final toasts = context.toasts;
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(l.ssoUnlinkTitle(name)),
        content: Text(l.ssoUnlinkBody),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: Text(l.cancel),
          ),
          FilledButton(
            key: const Key('sso.unlink.confirm'),
            onPressed: () => Navigator.pop(context, true),
            child: Text(l.ssoUnlink),
          ),
        ],
      ),
    );
    if (ok != true || !context.mounted) return;
    try {
      await ref.read(apiProvider).removeSsoLink();
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
    if (context.mounted) ref.invalidate(ssoStatusProvider);
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    ref.listen(ssoOutcomeProvider, (_, _) => ref.invalidate(ssoStatusProvider));
    final l = context.l10n;
    final theme = Theme.of(context);
    final sso = ref.watch(ssoStatusProvider).value;
    final name = sso?.name;
    if (sso == null || name == null) return const SizedBox.shrink();
    final account = sso.account;
    final here = ref.watch(ssoBrowserProvider).supported;
    return Column(
      children: [
        Row(
          children: [
            const Icon(Icons.login),
            const SizedBox(width: 16),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(l.ssoLogin(name), style: theme.textTheme.titleSmall),
                  Text(
                    account != null
                        ? sso.lastUsedAt == null
                              ? account
                              : '$account · ${l.passkeyLastUsed(formatRelativeDate(sso.lastUsedAt, locale: Localizations.localeOf(context).toString()))}'
                        : here
                        ? l.ssoBody
                        : l.ssoNeedBrowser,
                    style: theme.textTheme.bodySmall,
                  ),
                ],
              ),
            ),
            const SizedBox(width: 8),
            if (account != null)
              TextButton(
                key: const Key('sso.unlink'),
                onPressed: () => _unlink(context, ref, name),
                child: Text(l.ssoUnlink),
              )
            else if (here)
              FilledButton.tonal(
                key: const Key('sso.link'),
                onPressed: () => showDialog<void>(
                  context: context,
                  builder: (_) => _LinkDialog(name),
                ),
                child: Text(l.ssoLink),
              ),
          ],
        ),
        const Divider(height: 32),
      ],
    );
  }
}

/// Asks for the password (and code), then leaves for the provider.
class _LinkDialog extends ConsumerStatefulWidget {
  const _LinkDialog(this.name);
  final String name;

  @override
  ConsumerState<_LinkDialog> createState() => _LinkDialogState();
}

class _LinkDialogState extends ConsumerState<_LinkDialog> {
  final _password = TextEditingController();
  final _code = TextEditingController();
  String? _passwordError;
  String? _codeError;
  bool _busy = false;

  @override
  void dispose() {
    _password.dispose();
    _code.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    final l = context.l10n;
    final toasts = context.toasts;
    setState(() {
      _busy = true;
      _passwordError = _codeError = null;
    });
    try {
      final start = await ref
          .read(apiProvider)
          .beginSsoLink(password: _password.text, code: _code.text.trim());
      ref.read(ssoBrowserProvider).leave(start, link: true);
    } on ApiException catch (e) {
      if (!mounted) return;
      setState(() {
        switch (e) {
          case BadRequestException(message: 'wrong_password'):
            _passwordError = l.wrongPassword;
          case TotpRequiredException() ||
              BadRequestException(message: 'wrong_code'):
            _codeError = l.totpCodeInvalid;
          default:
            toasts.error(describeError(l, e));
        }
      });
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final twoFactor = ref.watch(currentUserProvider)?.totpEnabled ?? false;
    return AlertDialog(
      title: Text(l.ssoLinkTitle(widget.name)),
      content: SizedBox(
        width: 360,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(l.ssoLinkBody(widget.name)),
              const SizedBox(height: 16),
              TextField(
                key: const Key('sso.password'),
                controller: _password,
                obscureText: true,
                autofocus: true,
                autofillHints: const [AutofillHints.password],
                decoration: InputDecoration(
                  labelText: l.currentPassword,
                  errorText: _passwordError,
                ),
                onSubmitted: twoFactor || _busy ? null : (_) => _submit(),
              ),
              if (twoFactor)
                TextField(
                  key: const Key('sso.code'),
                  controller: _code,
                  maxLength: 12,
                  autofillHints: const [AutofillHints.oneTimeCode],
                  decoration: InputDecoration(
                    labelText: l.totpCodeLabel,
                    helperText: l.totpRecoveryHint,
                    errorText: _codeError,
                  ),
                  onSubmitted: _busy ? null : (_) => _submit(),
                ),
            ],
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('sso.submit'),
          onPressed: _busy ? null : _submit,
          child: Text(l.ssoContinue),
        ),
      ],
    );
  }
}
