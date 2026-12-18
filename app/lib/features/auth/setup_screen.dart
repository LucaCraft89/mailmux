import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../l10n/l10n.dart';
import 'auth_scaffold.dart';
import 'session_controller.dart';

/// First run: create the admin account (`POST /setup`), then sign in.
class SetupScreen extends ConsumerStatefulWidget {
  const SetupScreen({super.key});

  @override
  ConsumerState<SetupScreen> createState() => _SetupScreenState();
}

class _SetupScreenState extends ConsumerState<SetupScreen> {
  final _formKey = GlobalKey<FormState>();
  final _name = TextEditingController();
  final _email = TextEditingController();
  final _password = TextEditingController();
  final _confirm = TextEditingController();
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    for (final c in [_name, _email, _password, _confirm]) {
      c.dispose();
    }
    super.dispose();
  }

  Future<void> _submit() async {
    if (!_formKey.currentState!.validate()) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await ref
          .read(sessionProvider.notifier)
          .setupAdmin(
            email: _email.text,
            password: _password.text,
            displayName: _name.text,
          );
    } on ApiException catch (e) {
      if (mounted) setState(() => _error = describeError(context.l10n, e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    return AuthScaffold(
      title: l.setupTitle,
      subtitle: l.setupSubtitle,
      child: Form(
        key: _formKey,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            TextFormField(
              key: const Key('setup.name'),
              controller: _name,
              decoration: InputDecoration(labelText: l.displayNameLabel),
            ),
            const SizedBox(height: 16),
            TextFormField(
              key: const Key('setup.email'),
              controller: _email,
              keyboardType: TextInputType.emailAddress,
              decoration: InputDecoration(labelText: l.emailLabel),
              validator: (v) =>
                  (v == null || !v.contains('@')) ? l.emailInvalid : null,
            ),
            const SizedBox(height: 16),
            TextFormField(
              key: const Key('setup.password'),
              controller: _password,
              obscureText: true,
              decoration: InputDecoration(
                labelText: l.passwordLabel,
                helperText: l.passwordPolicy,
              ),
              validator: (v) =>
                  (v == null || v.length < 12) ? l.passwordPolicy : null,
            ),
            const SizedBox(height: 16),
            TextFormField(
              key: const Key('setup.confirm'),
              controller: _confirm,
              obscureText: true,
              decoration: InputDecoration(labelText: l.passwordConfirmLabel),
              validator: (v) => v != _password.text ? l.passwordMismatch : null,
              onFieldSubmitted: (_) => _submit(),
            ),
            if (_error != null) ...[
              const SizedBox(height: 12),
              Text(
                _error!,
                style: TextStyle(color: Theme.of(context).colorScheme.error),
              ),
            ],
            const SizedBox(height: 24),
            FilledButton(
              key: const Key('setup.submit'),
              onPressed: _busy ? null : _submit,
              child: _busy
                  ? const SizedBox.square(
                      dimension: 20,
                      child: CircularProgressIndicator(strokeWidth: 2),
                    )
                  : Text(l.setupButton),
            ),
          ],
        ),
      ),
    );
  }
}
