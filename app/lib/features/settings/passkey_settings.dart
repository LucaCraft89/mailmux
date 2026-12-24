import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/passkeys/passkeys.dart';
import '../../core/platform/platform_info.dart';
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';

final passkeyListProvider = FutureProvider.autoDispose<List<PasskeyInfo>>(
  (ref) => ref.watch(apiProvider).passkeys(),
);

/// Settings → Security: the passkeys that can log in, add one, remove one.
class PasskeyPanel extends ConsumerWidget {
  const PasskeyPanel({super.key});

  Future<void> _add(BuildContext context, WidgetRef ref) async {
    final added = await showDialog<bool>(
      context: context,
      builder: (_) => const AddPasskeyDialog(),
    );
    if (added != true || !context.mounted) return;
    ref.invalidate(passkeyListProvider);
    context.toasts.show(context.l10n.passkeyAdded);
  }

  Future<void> _remove(
    BuildContext context,
    WidgetRef ref,
    PasskeyInfo k,
  ) async {
    final l = context.l10n;
    final toasts = context.toasts;
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(l.passkeyRemoveTitle(k.name)),
        content: Text(l.passkeyRemoveBody),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: Text(l.cancel),
          ),
          FilledButton(
            key: const Key('passkey.remove.confirm'),
            onPressed: () => Navigator.pop(context, true),
            child: Text(l.passkeyRemove),
          ),
        ],
      ),
    );
    if (ok != true || !context.mounted) return;
    try {
      await ref.read(apiProvider).removePasskey(k.id);
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
    if (context.mounted) ref.invalidate(passkeyListProvider);
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final theme = Theme.of(context);
    final locale = Localizations.localeOf(context).toString();
    final here = ref.watch(passkeysProvider).supported;
    final usable = ref.watch(passkeysUsableProvider).value;
    final keys = ref.watch(passkeyListProvider).value ?? const [];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(
          children: [
            const Icon(Icons.fingerprint),
            const SizedBox(width: 16),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(l.passkeysTitle, style: theme.textTheme.titleSmall),
                  Text(
                    !here
                        ? l.passkeysNeedBrowser
                        : usable == false
                        ? l.passkeysNeedUrl
                        : l.passkeysBody,
                    style: theme.textTheme.bodySmall,
                  ),
                ],
              ),
            ),
            if (usable ?? false) ...[
              const SizedBox(width: 8),
              FilledButton.tonal(
                key: const Key('passkey.add'),
                onPressed: () => _add(context, ref),
                child: Text(l.passkeyAdd),
              ),
            ],
          ],
        ),
        for (final k in keys)
          ListTile(
            key: Key('passkey.${k.id}'),
            contentPadding: const EdgeInsetsDirectional.only(start: 40),
            title: Text(k.name),
            subtitle: Text(
              k.lastUsedAt == null
                  ? l.passkeyNeverUsed(
                      formatRelativeDate(k.createdAt, locale: locale),
                    )
                  : l.passkeyLastUsed(
                      formatRelativeDate(k.lastUsedAt, locale: locale),
                    ),
            ),
            trailing: IconButton(
              tooltip: l.passkeyRemove,
              icon: const Icon(Icons.delete_outline),
              onPressed: () => _remove(context, ref, k),
            ),
          ),
      ],
    );
  }
}

/// Asks for the password (and code), then has the device make a passkey.
/// Pops true once the server has it.
class AddPasskeyDialog extends ConsumerStatefulWidget {
  const AddPasskeyDialog({super.key});

  @override
  ConsumerState<AddPasskeyDialog> createState() => _AddPasskeyDialogState();
}

class _AddPasskeyDialogState extends ConsumerState<AddPasskeyDialog> {
  final _name = TextEditingController(text: deviceName());
  final _password = TextEditingController();
  final _code = TextEditingController();
  String? _passwordError;
  String? _codeError;
  String? _error;
  bool _busy = false;

  @override
  void dispose() {
    for (final c in [_name, _password, _code]) {
      c.dispose();
    }
    super.dispose();
  }

  Future<void> _submit() async {
    final l = context.l10n;
    final api = ref.read(apiProvider);
    setState(() {
      _busy = true;
      _passwordError = _codeError = _error = null;
    });
    try {
      final c = await api.beginPasskey(
        password: _password.text,
        code: _code.text.trim(),
      );
      final credential = await ref.read(passkeysProvider).create(c.options);
      await api.confirmPasskey(
        id: c.id,
        name: _name.text,
        credential: credential,
      );
      if (mounted) Navigator.pop(context, true);
    } on PasskeyCancelled {
      if (mounted) setState(() => _error = l.passkeyFailed);
    } on ApiException catch (e) {
      if (!mounted) return;
      setState(() {
        switch (e) {
          case BadRequestException(message: 'wrong_password'):
            _passwordError = l.wrongPassword;
          case TotpRequiredException() ||
              BadRequestException(message: 'wrong_code'):
            _codeError = l.totpCodeInvalid;
          case BadRequestException(message: 'passkey_refused'):
            _error = l.passkeyFailed;
          default:
            _error = describeError(l, e);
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
      title: Text(l.passkeyAdd),
      content: SizedBox(
        width: 360,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              TextField(
                key: const Key('passkey.name'),
                controller: _name,
                maxLength: 100,
                decoration: InputDecoration(
                  labelText: l.passkeyName,
                  counterText: '',
                ),
              ),
              const SizedBox(height: 8),
              TextField(
                key: const Key('passkey.password'),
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
                  key: const Key('passkey.code'),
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
              if (_error != null) ...[
                const SizedBox(height: 8),
                Text(
                  _error!,
                  key: const Key('passkey.error'),
                  style: TextStyle(color: Theme.of(context).colorScheme.error),
                ),
              ],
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
          key: const Key('passkey.submit'),
          onPressed: _busy ? null : _submit,
          child: Text(l.passkeyAdd),
        ),
      ],
    );
  }
}
