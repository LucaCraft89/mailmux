import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/json.dart';
import '../../core/api/models.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import 'accounts_controller.dart';
import 'accounts_screen.dart';
import 'reconnect.dart';
import '../../core/toast/toast.dart';
import '../../core/widgets/guide_link.dart';
import '../../core/widgets/page_column.dart';
import '../theme/theme_settings.dart';

enum _Protocol { imap, pop3, jmap, ews }

class ImapPreset {
  const ImapPreset(
    this.name,
    this.imapHost,
    this.imapPort,
    this.imapSecurity,
    this.smtpHost,
    this.smtpPort,
    this.smtpSecurity, {
    this.noteKey,
    this.pop3Host,
    this.jmapUrl,
    this.excludeFolders = const [],
    this.smtpSavesSent = false,
    this.idp,
  });
  final String name;
  final String imapHost;
  final int imapPort;
  final Security imapSecurity;
  final String smtpHost;
  final int smtpPort;
  final Security smtpSecurity;

  /// POP3 server (port 995, TLS); null when the provider offers none.
  final String? pop3Host;

  /// JMAP session address; chosen over IMAP where there is one.
  final String? jmapUrl;

  /// Folders that only repeat mail from others.
  final List<String> excludeFolders;
  final bool smtpSavesSent;

  /// Shown under the form, e.g. "use an app password".
  final String? noteKey;

  /// Can also sign in through the browser, once the server is set up for it.
  final OAuthIdp? idp;
}

const imapPresets = <ImapPreset>[
  ImapPreset(
    'Gmail',
    'imap.gmail.com',
    993,
    Security.tls,
    'smtp.gmail.com',
    465,
    Security.tls,
    noteKey: 'appPassword',
    pop3Host: 'pop.gmail.com',
    idp: OAuthIdp.google,
  ),
  ImapPreset(
    'Outlook.com',
    'outlook.office365.com',
    993,
    Security.tls,
    'smtp-mail.outlook.com',
    587,
    Security.starttls,
    pop3Host: 'outlook.office365.com',
    idp: OAuthIdp.microsoft,
  ),
  ImapPreset(
    'iCloud',
    'imap.mail.me.com',
    993,
    Security.tls,
    'smtp.mail.me.com',
    587,
    Security.starttls,
    noteKey: 'appPassword',
  ),
  ImapPreset(
    'Yahoo',
    'imap.mail.yahoo.com',
    993,
    Security.tls,
    'smtp.mail.yahoo.com',
    465,
    Security.tls,
    noteKey: 'appPassword',
    pop3Host: 'pop.mail.yahoo.com',
  ),
  ImapPreset(
    'Fastmail',
    'imap.fastmail.com',
    993,
    Security.tls,
    'smtp.fastmail.com',
    465,
    Security.tls,
    noteKey: 'appPassword',
    pop3Host: 'pop.fastmail.com',
    jmapUrl: 'https://api.fastmail.com/jmap/session',
  ),
  ImapPreset(
    'Libero',
    'imapmail.libero.it',
    993,
    Security.tls,
    'smtp.libero.it',
    465,
    Security.tls,
    pop3Host: 'popmail.libero.it',
  ),
  ImapPreset(
    'GMX',
    'imap.gmx.net',
    993,
    Security.tls,
    'mail.gmx.net',
    587,
    Security.starttls,
    pop3Host: 'pop.gmx.net',
  ),
  // The container of docs/accounts/proton.md.
  ImapPreset(
    'Proton Mail (Bridge)',
    'bridge',
    2143,
    Security.starttls,
    'bridge',
    2025,
    Security.starttls,
    noteKey: 'protonBridge',
    excludeFolders: ['All Mail', 'Starred'],
    smtpSavesSent: true,
  ),
];

/// Add an IMAP, POP3, JMAP or Exchange account, or (with [reauthFor]) send new
/// credentials with `PUT /accounts/{id}/config`.
class AddAccountScreen extends ConsumerStatefulWidget {
  const AddAccountScreen({super.key, this.reauthFor});
  final Account? reauthFor;

  @override
  ConsumerState<AddAccountScreen> createState() => _AddAccountScreenState();
}

class _AddAccountScreenState extends ConsumerState<AddAccountScreen> {
  final _formKey = GlobalKey<FormState>();
  final _email = TextEditingController();
  final _name = TextEditingController();
  final _username = TextEditingController();
  final _password = TextEditingController();
  final _imapHost = TextEditingController();
  final _imapPort = TextEditingController(text: '993');
  final _smtpHost = TextEditingController();
  final _smtpPort = TextEditingController(text: '465');
  Security _imapSec = Security.tls;
  Security _smtpSec = Security.tls;
  ImapPreset? _preset;
  bool _busy = false;
  String? _error;
  String? _pinnedImap;
  String? _pinnedSmtp;
  bool _usernameTouched = false;
  _Protocol _protocol = _Protocol.imap;
  bool get _pop3 => _protocol == _Protocol.pop3;
  bool get _jmap => _protocol == _Protocol.jmap;
  bool get _ews => _protocol == _Protocol.ews;

  /// One server for everything, known by its address.
  bool get _oneServer => _jmap || _ews;
  final _url = TextEditingController();

  /// JMAP: an API token instead of a username and password.
  bool _wantToken = true;
  bool get _token => _jmap && _wantToken;
  bool _leaveOnServer = true;
  final _deleteDays = TextEditingController(text: '14');

  /// Reconnect: the stored settings (without the password).
  Json? _stored;

  @override
  void initState() {
    super.initState();
    final a = widget.reauthFor;
    if (a != null) {
      _email.text = a.email;
      _name.text = a.displayName;
      _username.text = a.email;
      _usernameTouched = true;
      _protocol = _Protocol.values.asNameMap()[a.provider] ?? _Protocol.imap;
      _loadStored(a.id);
    }
    _email.addListener(() {
      if (!_usernameTouched) _username.text = _email.text.trim();
    });
  }

  Future<void> _loadStored(String id) async {
    try {
      final raw = await ref.read(apiProvider).accountConfig(id);
      if (!mounted) return;
      if (_oneServer) {
        setState(() {
          _stored = raw;
          _url.text = jString(raw, 'url');
          _username.text = jString(raw, 'username');
          _wantToken = _username.text.isEmpty;
        });
        return;
      }
      final c = ImapConfig.fromJson(raw);
      setState(() {
        _stored = raw;
        _username.text = c.username;
        _imapHost.text = c.host;
        _imapPort.text = '${c.port}';
        _imapSec = c.security;
        _smtpHost.text = c.smtp.host;
        _smtpPort.text = '${c.smtp.port}';
        _smtpSec = c.smtp.security;
        _pinnedImap = c.pinnedFingerprint;
        _pinnedSmtp = c.smtp.pinnedFingerprint;
        _leaveOnServer = c.deleteAfterDays == null;
        if (c.deleteAfterDays case final d?) _deleteDays.text = '$d';
      });
    } on ApiException {
      // Older server or not an IMAP account: the form starts empty.
    }
  }

  /// The password may stay empty on reconnect while the servers are the
  /// stored ones: the server keeps the current password.
  bool get _passwordOptional =>
      _stored != null &&
      (_oneServer
          ? _url.text.trim() == _stored!['url'] &&
                (_ews || _token == (_stored!['username'] == ''))
          : _imapHost.text.trim() == _stored!['host'] &&
                _smtpHost.text.trim() ==
                    (_stored!['smtp'] is Map
                        ? (_stored!['smtp'] as Map)['host']
                        : null));

  @override
  void dispose() {
    for (final c in [
      _email,
      _name,
      _username,
      _password,
      _imapHost,
      _imapPort,
      _smtpHost,
      _smtpPort,
      _deleteDays,
      _url,
    ]) {
      c.dispose();
    }
    super.dispose();
  }

  void _applyPreset(ImapPreset? p, {_Protocol? protocol}) {
    setState(() {
      _preset = p;
      if (p == null) return;
      if (protocol == null) {
        if (p.jmapUrl != null) {
          _protocol = _Protocol.jmap;
        } else if (_oneServer) {
          _protocol = _Protocol.imap;
        }
      }
      _url.text = p.jmapUrl ?? '';
      if (_pop3) {
        _imapHost.text = p.pop3Host ?? '';
        _imapPort.text = '995';
        _imapSec = Security.tls;
      } else {
        _imapHost.text = p.imapHost;
        _imapPort.text = '${p.imapPort}';
        _imapSec = p.imapSecurity;
      }
      _smtpHost.text = p.smtpHost;
      _smtpPort.text = '${p.smtpPort}';
      _smtpSec = p.smtpSecurity;
    });
  }

  ImapConfig _config() => ImapConfig(
    host: _imapHost.text.trim(),
    port: int.parse(_imapPort.text.trim()),
    security: _imapSec,
    username: _username.text.trim(),
    password: _password.text,
    pinnedFingerprint: _pinnedImap,
    smtp: SmtpSettings(
      host: _smtpHost.text.trim(),
      port: int.parse(_smtpPort.text.trim()),
      security: _smtpSec,
      pinnedFingerprint: _pinnedSmtp,
    ),
    pop3: _pop3,
    deleteAfterDays: _pop3 && !_leaveOnServer
        ? int.parse(_deleteDays.text.trim())
        : null,
    excludeFolders: _pop3 ? const [] : _preset?.excludeFolders ?? const [],
    smtpSavesSent: !_pop3 && (_preset?.smtpSavesSent ?? false),
  );

  Json _serverConfig() => {
    'url': _url.text.trim(),
    'email': _email.text.trim(),
    'username': _token ? '' : _username.text.trim(),
    'auth': {'method': 'password', 'password': _password.text},
  };

  /// Switch protocol, moving the incoming server to the other one's default.
  void _setProtocol(_Protocol p) {
    if (p == _protocol) return;
    _protocol = p;
    _pinnedImap = null;
    if (_oneServer && _username.text.isEmpty) {
      _username.text = _email.text.trim();
    }
    if (_ews) _preset = null;
    if (_preset != null) return _applyPreset(_preset, protocol: p);
    setState(() {
      final port = int.tryParse(_imapPort.text.trim());
      _imapPort.text = switch ((_pop3, port, _imapSec)) {
        (true, 993 || null, _) => '995',
        (true, 143, _) => '110',
        (false, 995 || null, _) => '993',
        (false, 110, _) => '143',
        _ => _imapPort.text,
      };
    });
  }

  Future<void> _submit() async {
    if (!_formKey.currentState!.validate()) return;
    final l = context.l10n;
    setState(() {
      _busy = true;
      _error = null;
    });
    final api = ref.read(apiProvider);
    try {
      if (_oneServer) {
        final old = widget.reauthFor;
        old != null
            ? await api.updateServerAccount(old.id, _serverConfig())
            : await api.addServerAccount(
                provider: _protocol.name,
                email: _email.text.trim(),
                displayName: _name.text.trim(),
                config: _serverConfig(),
              );
      } else if (widget.reauthFor != null) {
        await api.updateAccountConfig(
          widget.reauthFor!.id,
          _config(),
          base: _stored ?? const {},
        );
      } else {
        await api.addImapAccount(
          email: _email.text.trim(),
          displayName: _name.text.trim(),
          config: _config(),
        );
      }
      await ref.read(accountsProvider.notifier).refresh();
      if (!mounted) return;
      context.toasts.show(
        widget.reauthFor != null ? l.credentialsUpdated : l.accountAdded,
      );
      Navigator.of(context).pop();
    } on UntrustedCertificateException catch (e) {
      if (!mounted) return;
      setState(() => _busy = false);
      final trust = await _confirmCertificate(e);
      if (trust == true && mounted) {
        if (e.service == 'imap') {
          _pinnedImap = e.fingerprint;
          // One server, one certificate: do not ask again for sending.
          if (_imapHost.text.trim() == _smtpHost.text.trim()) {
            _pinnedSmtp ??= e.fingerprint;
          }
          return _submit();
        }
        if (e.service == 'smtp') {
          _pinnedSmtp = e.fingerprint;
          return _submit();
        }
        // An older server does not say whether IMAP or SMTP presented the
        // certificate: pin IMAP first; a second, different one is SMTP's.
        if (_pinnedImap == null) {
          _pinnedImap = e.fingerprint;
          if (_imapHost.text.trim() == _smtpHost.text.trim()) {
            _pinnedSmtp = e.fingerprint;
          }
        } else if (_pinnedImap != e.fingerprint) {
          _pinnedSmtp = e.fingerprint;
        } else {
          setState(() => _error = l.errorUnexpected);
          return;
        }
        return _submit();
      }
    } on ApiException catch (e) {
      if (mounted) setState(() => _error = describeError(l, e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<bool?> _confirmCertificate(UntrustedCertificateException e) {
    final l = context.l10n;
    return showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        scrollable: true,
        key: const Key('cert.dialog'),
        icon: const Icon(Icons.gpp_maybe_outlined),
        title: Text(l.certUntrustedTitle),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(l.certUntrustedBody),
            const SizedBox(height: 12),
            Text('SHA-256', style: Theme.of(ctx).textTheme.labelMedium),
            SelectableText(
              e.displayFingerprint,
              style: CodeFont.of(ctx, size: 12),
            ),
            const SizedBox(height: 8),
            TextButton.icon(
              onPressed: () =>
                  Clipboard.setData(ClipboardData(text: e.displayFingerprint)),
              icon: const Icon(Icons.copy, size: 16),
              label: Text(l.copy),
            ),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(l.cancel),
          ),
          FilledButton(
            key: const Key('cert.trust'),
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(l.certTrust),
          ),
        ],
      ),
    );
  }

  String? _port(String? v) {
    final n = int.tryParse(v?.trim() ?? '');
    return (n == null || n <= 0 || n > 65535) ? context.l10n.portInvalid : null;
  }

  String? _required(String? v) =>
      (v == null || v.trim().isEmpty) ? context.l10n.fieldRequired : null;

  Widget _securityPicker(Security value, ValueChanged<Security> onChanged) {
    final l = context.l10n;
    return SegmentedButton<Security>(
      showSelectedIcon: false,
      segments: [
        ButtonSegment(value: Security.tls, label: Text(l.securityTls)),
        ButtonSegment(
          value: Security.starttls,
          label: Text(l.securityStarttls),
        ),
        ButtonSegment(value: Security.plain, label: Text(l.securityPlain)),
      ],
      selected: {value},
      onSelectionChanged: (s) => setState(() => onChanged(s.first)),
    );
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final reauth = widget.reauthFor != null;
    final t = Theme.of(context);
    return Scaffold(
      appBar: AppBar(title: Text(reauth ? l.updateCredentials : l.addAccount)),
      body: PageColumn(
        maxWidth: 640,
        child: Form(
          key: _formKey,
          child: ListView(
            padding: const EdgeInsets.all(16),
            children: [
              if (widget.reauthFor?.statusDetail case final why?
                  when why.isNotEmpty) ...[
                Card(
                  key: const Key('add.statusDetail'),
                  color: t.colorScheme.errorContainer,
                  child: Padding(
                    padding: const EdgeInsets.all(12),
                    child: Text(
                      why,
                      style: TextStyle(color: t.colorScheme.onErrorContainer),
                    ),
                  ),
                ),
                const SizedBox(height: 16),
              ],
              Text(l.presetLabel, style: t.textTheme.titleSmall),
              const SizedBox(height: 8),
              Wrap(
                spacing: 8,
                runSpacing: 8,
                children: [
                  for (final p in imapPresets)
                    ChoiceChip(
                      label: Text(p.name),
                      selected: _preset == p,
                      onSelected: (_) => _applyPreset(p),
                    ),
                  ChoiceChip(
                    label: Text(l.presetCustom),
                    selected: _preset == null,
                    onSelected: (_) => _applyPreset(null),
                  ),
                ],
              ),
              if (_preset?.idp case final idp? when !_oneServer) ...[
                const SizedBox(height: 12),
                _OAuthCard(idp, key: ValueKey(idp)),
              ],
              if (!_oneServer && _preset?.noteKey == 'appPassword') ...[
                const SizedBox(height: 8),
                Text(l.appPasswordHint, style: t.textTheme.bodySmall),
              ],
              if (_preset?.noteKey == 'protonBridge') ...[
                const SizedBox(height: 8),
                Text(
                  l.protonBridgeHint,
                  key: const Key('add.proton'),
                  style: t.textTheme.bodySmall,
                ),
              ],
              const SizedBox(height: 16),
              if (!reauth) ...[
                Text(l.protocolLabel, style: t.textTheme.titleSmall),
                const SizedBox(height: 8),
                SegmentedButton<_Protocol>(
                  key: const Key('add.protocol'),
                  showSelectedIcon: false,
                  segments: const [
                    ButtonSegment(value: _Protocol.imap, label: Text('IMAP')),
                    ButtonSegment(value: _Protocol.pop3, label: Text('POP3')),
                    ButtonSegment(value: _Protocol.jmap, label: Text('JMAP')),
                    ButtonSegment(
                      value: _Protocol.ews,
                      label: Text('Exchange'),
                    ),
                  ],
                  selected: {_protocol},
                  onSelectionChanged: (s) => _setProtocol(s.first),
                ),
                const SizedBox(height: 16),
              ],
              TextFormField(
                key: const Key('add.email'),
                controller: _email,
                enabled: !reauth,
                keyboardType: TextInputType.emailAddress,
                decoration: InputDecoration(labelText: l.emailLabel),
                validator: (v) =>
                    (v == null || !v.contains('@')) ? l.emailInvalid : null,
              ),
              const SizedBox(height: 12),
              if (!reauth) ...[
                TextFormField(
                  key: const Key('add.name'),
                  controller: _name,
                  decoration: InputDecoration(labelText: l.displayNameLabel),
                ),
                const SizedBox(height: 12),
              ],
              if (_oneServer) ...[
                Text(
                  _ews ? l.ewsHint : l.jmapHint,
                  style: t.textTheme.bodySmall,
                ),
                const SizedBox(height: 12),
                TextFormField(
                  key: Key(_ews ? 'add.ewsUrl' : 'add.jmapUrl'),
                  controller: _url,
                  keyboardType: TextInputType.url,
                  decoration: InputDecoration(
                    labelText: l.jmapServer,
                    hintText: 'mail.example.com',
                  ),
                  validator: _required,
                ),
                const SizedBox(height: 12),
              ],
              if (_jmap) ...[
                SegmentedButton<bool>(
                  key: const Key('add.jmapSignIn'),
                  segments: [
                    ButtonSegment(value: true, label: Text(l.jmapToken)),
                    ButtonSegment(value: false, label: Text(l.passwordLabel)),
                  ],
                  selected: {_token},
                  onSelectionChanged: (s) => setState(() {
                    _wantToken = s.first;
                    if (_username.text.isEmpty) {
                      _username.text = _email.text.trim();
                    }
                  }),
                ),
                const SizedBox(height: 12),
              ],
              if (!_token)
                TextFormField(
                  key: const Key('add.username'),
                  controller: _username,
                  onChanged: (_) => _usernameTouched = true,
                  decoration: InputDecoration(
                    labelText: l.usernameLabel,
                    helperText: _ews ? l.ewsUsernameHint : null,
                  ),
                  validator: _required,
                ),
              const SizedBox(height: 12),
              TextFormField(
                key: const Key('add.password'),
                controller: _password,
                obscureText: true,
                decoration: InputDecoration(
                  labelText: _token ? l.jmapToken : l.passwordLabel,
                  helperText: _stored != null
                      ? l.passwordKeepHint
                      : _token
                      ? l.jmapTokenHint
                      : null,
                  helperMaxLines: 3,
                ),
                validator: (v) => (v == null || v.isEmpty) && !_passwordOptional
                    ? l.fieldRequired
                    : null,
              ),
              const SizedBox(height: 24),
              if (!_oneServer) ...[
                Text(
                  _pop3 ? l.pop3Server : l.imapServer,
                  style: t.textTheme.titleSmall,
                ),
                if (_pop3) ...[
                  const SizedBox(height: 4),
                  Text(l.pop3Hint, style: t.textTheme.bodySmall),
                  if (_preset != null && _preset!.pop3Host == null) ...[
                    const SizedBox(height: 4),
                    Text(
                      l.pop3NoPreset,
                      key: const Key('add.pop3NoPreset'),
                      style: TextStyle(color: t.colorScheme.error),
                    ),
                  ],
                ],
                const SizedBox(height: 8),
                Row(
                  children: [
                    Expanded(
                      flex: 3,
                      child: TextFormField(
                        key: const Key('add.imapHost'),
                        controller: _imapHost,
                        decoration: InputDecoration(labelText: l.hostLabel),
                        validator: _required,
                      ),
                    ),
                    const SizedBox(width: 12),
                    Expanded(
                      child: TextFormField(
                        key: const Key('add.imapPort'),
                        controller: _imapPort,
                        keyboardType: TextInputType.number,
                        decoration: InputDecoration(labelText: l.portLabel),
                        validator: _port,
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                _securityPicker(_imapSec, (s) => _imapSec = s),
                if (_pop3) ...[
                  const SizedBox(height: 8),
                  SwitchListTile(
                    key: const Key('add.leaveOnServer'),
                    contentPadding: EdgeInsets.zero,
                    title: Text(l.pop3LeaveOnServer),
                    value: _leaveOnServer,
                    onChanged: (v) => setState(() => _leaveOnServer = v),
                  ),
                  if (!_leaveOnServer)
                    TextFormField(
                      key: const Key('add.deleteDays'),
                      controller: _deleteDays,
                      keyboardType: TextInputType.number,
                      decoration: InputDecoration(
                        labelText: l.pop3DeleteAfterDays,
                        helperText: l.pop3DeleteHint,
                      ),
                      validator: (v) {
                        final n = int.tryParse(v?.trim() ?? '');
                        return (n == null || n < 0 || n > 3650)
                            ? l.fieldRequired
                            : null;
                      },
                    ),
                ],
                const SizedBox(height: 24),
                Text(l.smtpServer, style: t.textTheme.titleSmall),
                const SizedBox(height: 8),
                Row(
                  children: [
                    Expanded(
                      flex: 3,
                      child: TextFormField(
                        key: const Key('add.smtpHost'),
                        controller: _smtpHost,
                        decoration: InputDecoration(labelText: l.hostLabel),
                        validator: _required,
                      ),
                    ),
                    const SizedBox(width: 12),
                    Expanded(
                      child: TextFormField(
                        key: const Key('add.smtpPort'),
                        controller: _smtpPort,
                        keyboardType: TextInputType.number,
                        decoration: InputDecoration(labelText: l.portLabel),
                        validator: _port,
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                _securityPicker(_smtpSec, (s) => _smtpSec = s),
                if (_imapSec == Security.plain ||
                    _smtpSec == Security.plain) ...[
                  const SizedBox(height: 8),
                  Text(
                    l.plainWarning,
                    style: TextStyle(color: t.colorScheme.error),
                  ),
                ],
                if (_pinnedImap != null || _pinnedSmtp != null) ...[
                  const SizedBox(height: 8),
                  Text(l.certPinned, style: t.textTheme.bodySmall),
                ],
              ],
              if (_error != null) ...[
                const SizedBox(height: 12),
                Text(
                  _error!,
                  key: const Key('add.error'),
                  style: TextStyle(color: t.colorScheme.error),
                ),
              ],
              const SizedBox(height: 24),
              FilledButton(
                key: const Key('add.submit'),
                onPressed: _busy ? null : _submit,
                child: _busy
                    ? Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          const SizedBox.square(
                            dimension: 18,
                            child: CircularProgressIndicator(strokeWidth: 2),
                          ),
                          const SizedBox(width: 12),
                          Text(l.checkingConnection),
                        ],
                      )
                    : Text(reauth ? l.save : l.addAccount),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Signing in through the browser instead of with a password: the button where
/// the server is set up for it, and always the way to the guide.
class _OAuthCard extends ConsumerWidget {
  const _OAuthCard(this.idp, {super.key});
  final OAuthIdp idp;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final ready = ref.watch(oauthConfiguredProvider(idp)).value;
    if (ready == null) return const SizedBox.shrink();
    final l = context.l10n;
    final t = Theme.of(context);
    final (name, page) = switch (idp) {
      OAuthIdp.google => ('Google', 'accounts/gmail'),
      OAuthIdp.microsoft => ('Microsoft', 'accounts/outlook'),
    };
    return Card.filled(
      key: const Key('add.oauth'),
      margin: EdgeInsets.zero,
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(l.oauthSignIn(name), style: t.textTheme.titleSmall),
            const SizedBox(height: 4),
            Text(
              ready
                  ? l.oauthReady
                  : ref.watch(currentUserProvider)?.isAdmin ?? false
                  ? l.oauthMissingAdmin
                  : l.oauthMissing,
              style: t.textTheme.bodyMedium,
            ),
            if (idp == OAuthIdp.microsoft) ...[
              const SizedBox(height: 4),
              Text(l.oauthOutlookOnly, style: t.textTheme.bodyMedium),
            ],
            const SizedBox(height: 12),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                if (ready)
                  FilledButton.icon(
                    key: const Key('add.oauth.start'),
                    onPressed: () async {
                      final opened = await connectOAuth(context, ref, idp);
                      // The new account appears in the list behind this page.
                      if (opened && context.mounted) {
                        await Navigator.of(context).maybePop();
                      }
                    },
                    icon: const Icon(Icons.open_in_browser),
                    label: Text(l.oauthSignIn(name)),
                  ),
                GuideLink(page, key: const Key('add.oauth.guide')),
              ],
            ),
          ],
        ),
      ),
    );
  }
}
