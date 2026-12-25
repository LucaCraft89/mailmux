import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/browser_login/browser_login.dart';
import '../../core/passkeys/passkeys.dart';
import '../../core/sso/sso.dart';
import '../../l10n/l10n.dart';
import 'auth_scaffold.dart';
import 'session_controller.dart';

/// Server URL (when needed), then email + password, then an optional TOTP step.
class LoginScreen extends ConsumerStatefulWidget {
  const LoginScreen({super.key, this.askServer = false});
  final bool askServer;

  @override
  ConsumerState<LoginScreen> createState() => _LoginScreenState();
}

class _LoginScreenState extends ConsumerState<LoginScreen> {
  final _formKey = GlobalKey<FormState>();
  final _serverKey = GlobalKey<FormFieldState<String>>();
  late final _browser = ref.read(browserLoginProvider);
  final _server = TextEditingController();
  final _email = TextEditingController();
  final _password = TextEditingController();
  final _totp = TextEditingController();
  bool _needTotp = false;
  bool _busy = false;
  bool _inBrowser = false;
  bool _obscure = true;
  String? _error;

  @override
  void initState() {
    super.initState();
    final s = ref.read(sessionProvider).server;
    if (s != null) _server.text = s.toString();
  }

  @override
  void dispose() {
    if (_inBrowser) _browser.cancel();
    for (final c in [_server, _email, _password, _totp]) {
      c.dispose();
    }
    super.dispose();
  }

  Future<void> _passkey() async {
    final l = context.l10n;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await ref.read(sessionProvider.notifier).loginWithPasskey();
    } on PasskeyCancelled {
      // The browser has said why.
    } on UnauthorizedException {
      if (mounted) setState(() => _error = l.passkeyLoginFailed);
    } on ApiException catch (e) {
      if (mounted) setState(() => _error = describeError(l, e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _sso() async {
    final l = context.l10n;
    ref.read(ssoOutcomeProvider.notifier).set(null);
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await ref.read(sessionProvider.notifier).loginWithSso();
    } on ApiException catch (e) {
      if (mounted) setState(() => _error = describeError(l, e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _inTheBrowser() async {
    if (widget.askServer && !_serverKey.currentState!.validate()) return;
    final l = context.l10n;
    setState(() {
      _busy = true;
      _inBrowser = true;
      _error = null;
    });
    final session = ref.read(sessionProvider.notifier);
    try {
      if (widget.askServer) {
        await session.setServer(_server.text);
        if (ref.read(sessionProvider).phase == SessionPhase.needsSetup) return;
      }
      await session.loginWithBrowser((
        title: l.browserLoginDone,
        text: l.browserLoginDoneHint,
      ));
    } on FormatException {
      if (mounted) setState(() => _error = l.serverUrlInvalid);
    } on BrowserLoginTooOld {
      if (mounted) setState(() => _error = l.browserLoginTooOld);
    } on BrowserNotOpened {
      if (mounted) setState(() => _error = l.browserLoginNoBrowser);
    } on UnauthorizedException {
      if (mounted) setState(() => _error = l.browserLoginExpired);
    } on ApiException catch (e) {
      if (mounted) setState(() => _error = describeError(l, e));
    } finally {
      if (mounted) {
        setState(() {
          _busy = false;
          _inBrowser = false;
        });
      }
    }
  }

  Future<void> _submit() async {
    if (!_formKey.currentState!.validate()) return;
    final l = context.l10n;
    ref.read(ssoOutcomeProvider.notifier).set(null);
    setState(() {
      _busy = true;
      _error = null;
    });
    final session = ref.read(sessionProvider.notifier);
    try {
      if (widget.askServer) {
        await session.setServer(_server.text);
        if (ref.read(sessionProvider).phase == SessionPhase.needsSetup) return;
      }
      await session.login(
        email: _email.text,
        password: _password.text,
        totp: _needTotp ? _totp.text.trim() : null,
      );
    } on TotpRequiredException {
      setState(() => _needTotp = true);
    } on FormatException {
      setState(() => _error = l.serverUrlInvalid);
    } on UnauthorizedException {
      setState(
        () => _error = _needTotp ? l.loginTotpWrong : l.loginWrongCredentials,
      );
    } on ApiException catch (e) {
      setState(() => _error = describeError(l, e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final sso = ref.watch(ssoNameProvider).value;
    final error =
        _error ??
        switch (ref.watch(ssoOutcomeProvider)) {
          SsoOutcome.unlinked => l.ssoUnlinked,
          SsoOutcome.failed => l.ssoFailed,
          _ => null,
        };
    return AuthScaffold(
      title: l.loginTitle,
      subtitle: _needTotp
          ? l.loginTotpPrompt
          : ref.watch(appRequestProvider).pending != null
          ? l.browserLoginSubtitle
          : l.loginSubtitle,
      child: Form(
        key: _formKey,
        child: AutofillGroup(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (widget.askServer) ...[
                KeyedSubtree(
                  key: const Key('login.server'),
                  child: TextFormField(
                    key: _serverKey,
                    controller: _server,
                    enabled: !_needTotp,
                    keyboardType: TextInputType.url,
                    decoration: InputDecoration(
                      labelText: l.serverUrlLabel,
                      hintText: 'https://mail.example.com',
                    ),
                    validator: (v) => (v == null || v.trim().isEmpty)
                        ? l.fieldRequired
                        : null,
                  ),
                ),
                const SizedBox(height: 16),
              ],
              if (!_needTotp) ...[
                TextFormField(
                  key: const Key('login.email'),
                  controller: _email,
                  keyboardType: TextInputType.emailAddress,
                  autofillHints: const [
                    AutofillHints.username,
                    AutofillHints.email,
                  ],
                  decoration: InputDecoration(labelText: l.emailLabel),
                  validator: (v) =>
                      (v == null || !v.contains('@')) ? l.emailInvalid : null,
                ),
                const SizedBox(height: 16),
                TextFormField(
                  key: const Key('login.password'),
                  controller: _password,
                  obscureText: _obscure,
                  autofillHints: const [AutofillHints.password],
                  decoration: InputDecoration(
                    labelText: l.passwordLabel,
                    suffixIcon: IconButton(
                      tooltip: _obscure ? l.showPassword : l.hidePassword,
                      icon: Icon(
                        _obscure ? Icons.visibility : Icons.visibility_off,
                      ),
                      onPressed: () => setState(() => _obscure = !_obscure),
                    ),
                  ),
                  validator: (v) =>
                      (v == null || v.isEmpty) ? l.fieldRequired : null,
                  onFieldSubmitted: (_) => _submit(),
                ),
              ] else
                TextFormField(
                  key: const Key('login.totp'),
                  controller: _totp,
                  autofocus: true,
                  keyboardType: TextInputType.visiblePassword,
                  autofillHints: const [AutofillHints.oneTimeCode],
                  maxLength: 12,
                  decoration: InputDecoration(
                    labelText: l.totpCodeLabel,
                    helperText: l.totpRecoveryHint,
                    prefixIcon: const Icon(Icons.pin_outlined),
                  ),
                  validator: (v) =>
                      isSecondFactorCode(v ?? '') ? null : l.totpCodeInvalid,
                  onFieldSubmitted: (_) => _submit(),
                ),
              if (error != null) ...[
                const SizedBox(height: 12),
                Text(
                  error,
                  key: const Key('login.error'),
                  style: TextStyle(color: Theme.of(context).colorScheme.error),
                ),
              ],
              const SizedBox(height: 24),
              FilledButton(
                key: const Key('login.submit'),
                onPressed: _busy ? null : _submit,
                child: _busy
                    ? const SizedBox.square(
                        dimension: 20,
                        child: CircularProgressIndicator(strokeWidth: 2),
                      )
                    : Text(_needTotp ? l.verifyButton : l.loginButton),
              ),
              if (!_needTotp && _browser.supported) ...[
                const SizedBox(height: 12),
                if (_inBrowser) ...[
                  Text(l.browserLoginWaiting, textAlign: TextAlign.center),
                  TextButton(
                    key: const Key('login.browser.cancel'),
                    onPressed: _browser.cancel,
                    child: Text(l.cancel),
                  ),
                ] else
                  OutlinedButton.icon(
                    key: const Key('login.browser'),
                    onPressed: _busy ? null : _inTheBrowser,
                    icon: const Icon(Icons.open_in_browser),
                    label: Text(l.browserLogin),
                  ),
              ],
              if (!_needTotp &&
                  !widget.askServer &&
                  (ref.watch(passkeysUsableProvider).value ?? false)) ...[
                const SizedBox(height: 12),
                OutlinedButton.icon(
                  key: const Key('login.passkey'),
                  onPressed: _busy ? null : _passkey,
                  icon: const Icon(Icons.fingerprint),
                  label: Text(l.passkeyLogin),
                ),
              ],
              if (!_needTotp && !widget.askServer && sso != null) ...[
                const SizedBox(height: 12),
                OutlinedButton.icon(
                  key: const Key('login.sso'),
                  onPressed: _busy ? null : _sso,
                  icon: const Icon(Icons.login),
                  label: Text(l.ssoLogin(sso)),
                ),
              ],
              if (_needTotp)
                TextButton(
                  onPressed: () => setState(() {
                    _needTotp = false;
                    _totp.clear();
                  }),
                  child: Text(l.back),
                )
              else if (!widget.askServer)
                TextButton(
                  onPressed: () =>
                      ref.read(sessionProvider.notifier).changeServer(),
                  child: Text(l.changeServer),
                ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Six digits from an authenticator app, or a 10-symbol recovery code
/// (dashes and spaces ignored). The server decides which it is.
bool isSecondFactorCode(String v) {
  final t = v.trim();
  if (RegExp(r'^\d{6}$').hasMatch(t)) return true;
  return RegExp(r'^[A-Za-z0-9]{10}$')
      .hasMatch(t.replaceAll(RegExp(r'[-\s]'), ''));
}
