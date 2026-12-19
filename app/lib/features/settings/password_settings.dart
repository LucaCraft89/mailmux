import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';

const minPasswordLength = 12;

/// "Change password" row for Settings → Security.
class PasswordPanel extends ConsumerWidget {
  const PasswordPanel({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    return Row(
      children: [
        const Icon(Icons.key_outlined),
        const SizedBox(width: 16),
        Expanded(
          child: Text(
            l.password,
            style: Theme.of(context).textTheme.titleSmall,
          ),
        ),
        FilledButton.tonal(
          key: const Key('password.change'),
          onPressed: () async {
            final totp = ref.read(currentUserProvider)?.totpEnabled ?? false;
            final ok = await showDialog<bool>(
              context: context,
              builder: (_) => ChangePasswordDialog(needsCode: totp),
            );
            if (ok == true && context.mounted) {
              ScaffoldMessenger.of(context)
                  .showSnackBar(SnackBar(content: Text(l.passwordChanged)));
            }
          },
          child: Text(l.passwordChange),
        ),
      ],
    );
  }
}

class ChangePasswordDialog extends ConsumerStatefulWidget {
  const ChangePasswordDialog({super.key, required this.needsCode});
  final bool needsCode;

  @override
  ConsumerState<ChangePasswordDialog> createState() =>
      _ChangePasswordDialogState();
}

class _ChangePasswordDialogState extends ConsumerState<ChangePasswordDialog> {
  final _form = GlobalKey<FormState>();
  final _current = TextEditingController();
  final _new = TextEditingController();
  final _confirm = TextEditingController();
  final _code = TextEditingController();
  String? _currentError;
  String? _codeError;
  String? _error;
  bool _busy = false;

  @override
  void dispose() {
    for (final c in [_current, _new, _confirm, _code]) {
      c.dispose();
    }
    super.dispose();
  }

  Future<void> _submit() async {
    if (!_form.currentState!.validate()) return;
    final l = context.l10n;
    setState(() {
      _busy = true;
      _currentError = _codeError = _error = null;
    });
    try {
      await ref
          .read(apiProvider)
          .changePassword(
            currentPassword: _current.text,
            newPassword: _new.text,
            code: widget.needsCode ? _code.text.trim() : null,
          );
      if (mounted) Navigator.pop(context, true);
    } on ApiException catch (e) {
      setState(() {
        switch (e) {
          case BadRequestException(message: 'wrong_password'):
            _currentError = l.wrongPassword;
          case BadRequestException(message: 'wrong_code') ||
              TotpRequiredException():
            _codeError = l.totpCodeInvalid;
          case BadRequestException(:final message):
            _error = message;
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
    return AlertDialog(
      title: Text(l.passwordChange),
      content: SizedBox(
        width: 360,
        child: Form(
          key: _form,
          child: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                Text(l.passwordChangeBody),
                const SizedBox(height: 8),
                TextFormField(
                  key: const Key('password.current'),
                  controller: _current,
                  obscureText: true,
                  autofocus: true,
                  autofillHints: const [AutofillHints.password],
                  decoration: InputDecoration(
                    labelText: l.currentPassword,
                    errorText: _currentError,
                  ),
                  validator: (v) =>
                      (v == null || v.isEmpty) ? l.fieldRequired : null,
                ),
                TextFormField(
                  key: const Key('password.new'),
                  controller: _new,
                  obscureText: true,
                  autofillHints: const [AutofillHints.newPassword],
                  decoration: InputDecoration(labelText: l.passwordNew),
                  validator: (v) => (v ?? '').length < minPasswordLength
                      ? l.passwordTooShort(minPasswordLength)
                      : null,
                ),
                TextFormField(
                  key: const Key('password.confirm'),
                  controller: _confirm,
                  obscureText: true,
                  autofillHints: const [AutofillHints.newPassword],
                  decoration: InputDecoration(labelText: l.passwordConfirm),
                  validator: (v) => v != _new.text ? l.passwordMismatch : null,
                ),
                if (widget.needsCode)
                  TextFormField(
                    key: const Key('password.code'),
                    controller: _code,
                    maxLength: 12,
                    autofillHints: const [AutofillHints.oneTimeCode],
                    decoration: InputDecoration(
                      labelText: l.totpCodeLabel,
                      helperText: l.totpRecoveryHint,
                      errorText: _codeError,
                    ),
                    onFieldSubmitted: (_) => _submit(),
                  ),
                if (_error != null) ...[
                  const SizedBox(height: 8),
                  Text(
                    _error!,
                    style: TextStyle(
                      color: Theme.of(context).colorScheme.error,
                    ),
                  ),
                ],
              ],
            ),
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('password.submit'),
          onPressed: _busy ? null : _submit,
          child: Text(l.passwordChange),
        ),
      ],
    );
  }
}
