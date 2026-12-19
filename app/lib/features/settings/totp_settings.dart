import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:qr_flutter/qr_flutter.dart';

import '../../core/api/api_client.dart';
import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';

/// Two-factor login: turn on (QR + password + code, then recovery codes),
/// new recovery codes, turn off. Every change asks for the password again so
/// a borrowed or stolen session cannot change it.
class TotpPanel extends ConsumerWidget {
  const TotpPanel({super.key});

  static const lowRecoveryCodes = 3;

  void _snack(BuildContext context, String text) {
    if (!context.mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(text)));
  }

  Future<void> _enroll(BuildContext context, WidgetRef ref) async {
    final l = context.l10n;
    try {
      final e = await ref.read(apiProvider).beginTotp();
      if (!context.mounted) return;
      final codes = await showDialog<List<String>>(
        context: context,
        barrierDismissible: false,
        builder: (_) => TotpEnrollDialog(enrollment: e),
      );
      if (codes == null) return;
      await ref.read(sessionProvider.notifier).refreshMe();
      if (!context.mounted) return;
      await showRecoveryCodes(context, codes);
      if (context.mounted) _snack(context, l.totpEnabled);
    } on ApiException catch (e) {
      if (context.mounted) _snack(context, describeError(l, e));
    }
  }

  Future<void> _regenerate(BuildContext context, WidgetRef ref) async {
    final l = context.l10n;
    final codes = await showDialog<List<String>>(
      context: context,
      builder: (_) => TotpReauthDialog(
        title: l.totpNewCodesTitle,
        body: l.totpNewCodesBody,
        action: l.totpNewCodes,
        run: (api, password, code) =>
            api.regenerateRecoveryCodes(password: password, code: code),
      ),
    );
    if (codes == null) return;
    await ref.read(sessionProvider.notifier).refreshMe();
    if (context.mounted) await showRecoveryCodes(context, codes);
  }

  Future<void> _disable(BuildContext context, WidgetRef ref) async {
    final l = context.l10n;
    final done = await showDialog<bool>(
      context: context,
      builder: (_) => TotpReauthDialog(
        title: l.totpDisableTitle,
        body: l.totpDisableBody,
        action: l.totpDisable,
        destructive: true,
        run: (api, password, code) async {
          await api.disableTotp(password: password, code: code);
          return true;
        },
      ),
    );
    if (done != true) return;
    await ref.read(sessionProvider.notifier).refreshMe();
    if (context.mounted) _snack(context, l.totpDisabled);
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final theme = Theme.of(context);
    final user = ref.watch(currentUserProvider);
    final enabled = user?.totpEnabled ?? false;
    final left = user?.recoveryCodesLeft ?? 0;
    final low = enabled && left <= lowRecoveryCodes;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(
          children: [
            Icon(
              enabled ? Icons.verified_user : Icons.shield_outlined,
              color: enabled ? theme.colorScheme.primary : null,
            ),
            const SizedBox(width: 16),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(l.totpTitle, style: theme.textTheme.titleSmall),
                  Text(
                    enabled ? l.totpOn : l.totpOff,
                    style: theme.textTheme.bodySmall,
                  ),
                ],
              ),
            ),
            if (!enabled)
              FilledButton.tonal(
                key: const Key('totp.enable'),
                onPressed: () => _enroll(context, ref),
                child: Text(l.totpEnable),
              ),
          ],
        ),
        if (enabled) ...[
          const SizedBox(height: 8),
          Padding(
            padding: const EdgeInsetsDirectional.only(start: 40),
            child: Text(
              key: const Key('totp.codesLeft'),
              low ? l.totpCodesLow(left) : l.totpCodesLeft(left),
              style: theme.textTheme.bodySmall?.copyWith(
                color: low ? theme.colorScheme.error : null,
              ),
            ),
          ),
          const SizedBox(height: 8),
          Padding(
            padding: const EdgeInsetsDirectional.only(start: 32),
            child: Wrap(
              spacing: 8,
              children: [
                TextButton.icon(
                  key: const Key('totp.newCodes'),
                  onPressed: () => _regenerate(context, ref),
                  icon: const Icon(Icons.password),
                  label: Text(l.totpNewCodes),
                ),
                TextButton.icon(
                  key: const Key('totp.disable'),
                  onPressed: () => _disable(context, ref),
                  icon: const Icon(Icons.remove_moderator_outlined),
                  label: Text(l.totpDisable),
                ),
              ],
            ),
          ),
        ],
      ],
    );
  }
}

/// Maps a reauth failure to the field it belongs to.
({String? password, String? code, String? other}) _reauthError(
  AppLocalizations l,
  ApiException e,
) => switch (e) {
  BadRequestException(message: 'wrong_password') => (
    password: l.wrongPassword,
    code: null,
    other: null,
  ),
  BadRequestException(message: 'wrong_code') => (
    password: null,
    code: l.totpCodeInvalid,
    other: null,
  ),
  _ => (password: null, code: null, other: describeError(l, e)),
};

class TotpEnrollDialog extends ConsumerStatefulWidget {
  const TotpEnrollDialog({super.key, required this.enrollment});
  final TotpEnrollment enrollment;

  @override
  ConsumerState<TotpEnrollDialog> createState() => _TotpEnrollDialogState();
}

class _TotpEnrollDialogState extends ConsumerState<TotpEnrollDialog> {
  final _code = TextEditingController();
  final _password = TextEditingController();
  String? _codeError;
  String? _passwordError;
  String? _error;
  bool _busy = false;

  @override
  void dispose() {
    _code.dispose();
    _password.dispose();
    super.dispose();
  }

  Future<void> _confirm() async {
    final l = context.l10n;
    setState(() {
      _busy = true;
      _codeError = _passwordError = _error = null;
    });
    try {
      final codes = await ref
          .read(apiProvider)
          .confirmTotp(
            secret: widget.enrollment.secret,
            code: _code.text.trim(),
            password: _password.text,
          );
      if (mounted) Navigator.pop(context, codes);
    } on ApiException catch (e) {
      final r = _reauthError(l, e);
      setState(() {
        _passwordError = r.password;
        _codeError = r.code;
        _error = r.other;
      });
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    return AlertDialog(
      title: Text(l.totpEnrollTitle),
      // Fixed width: AlertDialog sizes content by intrinsic width, which
      // QrImageView (a LayoutBuilder) cannot report.
      content: SizedBox(
        width: 360,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(l.totpEnrollBody),
              const SizedBox(height: 16),
              Container(
                color: Colors.white,
                padding: const EdgeInsets.all(8),
                child: QrImageView(
                  data: widget.enrollment.otpauthUri,
                  size: 200,
                  backgroundColor: Colors.white,
                ),
              ),
              const SizedBox(height: 8),
              SelectableText(
                widget.enrollment.secret,
                style: const TextStyle(fontFamily: 'monospace'),
              ),
              TextButton.icon(
                onPressed: () => Clipboard.setData(
                  ClipboardData(text: widget.enrollment.secret),
                ),
                icon: const Icon(Icons.copy, size: 16),
                label: Text(l.copy),
              ),
              const SizedBox(height: 8),
              TextField(
                key: const Key('totp.enroll.code'),
                controller: _code,
                keyboardType: TextInputType.number,
                maxLength: 6,
                decoration: InputDecoration(
                  labelText: l.totpCodeLabel,
                  errorText: _codeError,
                ),
              ),
              TextField(
                key: const Key('totp.enroll.password'),
                controller: _password,
                obscureText: true,
                autofillHints: const [AutofillHints.password],
                decoration: InputDecoration(
                  labelText: l.currentPassword,
                  errorText: _passwordError,
                ),
                onSubmitted: (_) => _confirm(),
              ),
              if (_error != null) ...[
                const SizedBox(height: 8),
                Text(
                  _error!,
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
          key: const Key('totp.enroll.confirm'),
          onPressed: _busy ? null : _confirm,
          child: Text(l.verifyButton),
        ),
      ],
    );
  }
}

/// Asks for the password and a second-factor code, then runs [run]; pops
/// with its result.
class TotpReauthDialog<T> extends ConsumerStatefulWidget {
  const TotpReauthDialog({
    super.key,
    required this.title,
    required this.body,
    required this.action,
    required this.run,
    this.destructive = false,
  });

  final String title;
  final String body;
  final String action;
  final bool destructive;
  final Future<T> Function(MailmuxApi api, String password, String code) run;

  @override
  ConsumerState<TotpReauthDialog<T>> createState() =>
      _TotpReauthDialogState<T>();
}

class _TotpReauthDialogState<T> extends ConsumerState<TotpReauthDialog<T>> {
  final _password = TextEditingController();
  final _code = TextEditingController();
  String? _passwordError;
  String? _codeError;
  String? _error;
  bool _busy = false;

  @override
  void dispose() {
    _password.dispose();
    _code.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    final l = context.l10n;
    setState(() {
      _busy = true;
      _passwordError = _codeError = _error = null;
    });
    try {
      final r = await widget.run(
        ref.read(apiProvider),
        _password.text,
        _code.text.trim(),
      );
      if (mounted) Navigator.pop(context, r);
    } on ApiException catch (e) {
      final r = _reauthError(l, e);
      setState(() {
        _passwordError = r.password;
        _codeError = r.code;
        _error = r.other;
      });
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final scheme = Theme.of(context).colorScheme;
    return AlertDialog(
      title: Text(widget.title),
      // Fixed width: AlertDialog sizes content by intrinsic width, which
      // QrImageView (a LayoutBuilder) cannot report.
      content: SizedBox(
        width: 360,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(widget.body),
              const SizedBox(height: 16),
              TextField(
                key: const Key('totp.reauth.password'),
                controller: _password,
                obscureText: true,
                autofocus: true,
                autofillHints: const [AutofillHints.password],
                decoration: InputDecoration(
                  labelText: l.currentPassword,
                  errorText: _passwordError,
                ),
              ),
              TextField(
                key: const Key('totp.reauth.code'),
                controller: _code,
                maxLength: 12,
                autofillHints: const [AutofillHints.oneTimeCode],
                decoration: InputDecoration(
                  labelText: l.totpCodeLabel,
                  helperText: l.totpRecoveryHint,
                  errorText: _codeError,
                ),
                onSubmitted: (_) => _submit(),
              ),
              if (_error != null)
                Text(_error!, style: TextStyle(color: scheme.error)),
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
          key: const Key('totp.reauth.submit'),
          style: widget.destructive
              ? FilledButton.styleFrom(
                  backgroundColor: scheme.error,
                  foregroundColor: scheme.onError,
                )
              : null,
          onPressed: _busy ? null : _submit,
          child: Text(widget.action),
        ),
      ],
    );
  }
}

/// Shows recovery codes once, with copy; closing needs an explicit
/// "I saved them" so they are not dismissed by accident.
Future<void> showRecoveryCodes(BuildContext context, List<String> codes) {
  final l = context.l10n;
  final text = codes.join('\n');
  return showDialog<void>(
    context: context,
    barrierDismissible: false,
    builder: (ctx) => AlertDialog(
      title: Text(l.totpCodesTitle),
      // Fixed width: AlertDialog sizes content by intrinsic width, which
      // QrImageView (a LayoutBuilder) cannot report.
      content: SizedBox(
        width: 360,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(l.totpCodesBody),
              const SizedBox(height: 16),
              SelectableText(
                key: const Key('totp.codes'),
                text,
                style: const TextStyle(fontFamily: 'monospace', height: 1.6),
              ),
              TextButton.icon(
                onPressed: () => Clipboard.setData(ClipboardData(text: text)),
                icon: const Icon(Icons.copy, size: 16),
                label: Text(l.copy),
              ),
            ],
          ),
        ),
      ),
      actions: [
        FilledButton(
          key: const Key('totp.codes.saved'),
          onPressed: () => Navigator.pop(ctx),
          child: Text(l.totpCodesSaved),
        ),
      ],
    ),
  );
}
