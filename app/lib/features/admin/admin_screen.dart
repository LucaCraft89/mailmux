import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../../core/toast/toast.dart';
import '../../core/files/file_saver.dart';
import '../../core/util/dates.dart';
import '../ai/ai.dart';
import 'backup_copy_card.dart';
import 'sso_tab.dart';

final adminUsersProvider = FutureProvider.autoDispose<List<Me>>(
  (ref) => ref.watch(apiProvider).adminUsers(),
);
final adminBackupsProvider = FutureProvider.autoDispose<BackupStatus>(
  (ref) => ref.watch(apiProvider).adminBackups(),
);
final adminOAuthProvider = FutureProvider.autoDispose
    .family<OAuthAdminConfig, OAuthIdp>(
      (ref, idp) => ref.watch(apiProvider).adminOAuth(idp),
    );

class AdminScreen extends ConsumerWidget {
  const AdminScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    return DefaultTabController(
      length: 6,
      child: Scaffold(
        appBar: AppBar(
          title: Text(l.admin),
          bottom: TabBar(
            isScrollable: true,
            tabAlignment: TabAlignment.start,
            tabs: [
              Tab(text: l.users),
              Tab(text: l.googleOAuth),
              Tab(text: l.microsoftOAuth),
              Tab(key: const Key('admin.tab.sso'), text: l.ssoTitle),
              Tab(key: const Key('admin.tab.ai'), text: l.aiTitle),
              Tab(key: const Key('admin.tab.backups'), text: l.backups),
            ],
          ),
        ),
        body: const TabBarView(
          children: [
            _UsersTab(),
            _OAuthTab(OAuthIdp.google),
            _OAuthTab(OAuthIdp.microsoft),
            SsoTab(),
            AiTab(),
            _BackupsTab(),
          ],
        ),
      ),
    );
  }
}

class _UsersTab extends ConsumerWidget {
  const _UsersTab();

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final async = ref.watch(adminUsersProvider);
    return Scaffold(
      floatingActionButton: FloatingActionButton.extended(
        onPressed: () async {
          final created = await showDialog<bool>(
            context: context,
            builder: (_) => const _CreateUserDialog(),
          );
          if (created == true) ref.invalidate(adminUsersProvider);
        },
        icon: const Icon(Icons.person_add_alt),
        label: Text(l.createUser),
      ),
      body: async.when(
        loading: () => const Center(child: LoadingIndicator()),
        error: (e, _) => Center(child: Text(describeError(l, e))),
        data: (users) => ListView(
          padding: const EdgeInsets.all(16),
          children: [
            for (final u in users)
              ListTile(
                leading: Icon(
                  u.isAdmin ? Icons.admin_panel_settings : Icons.person_outline,
                ),
                title: Text(u.displayName.isEmpty ? u.email : u.displayName),
                subtitle: Text(u.email),
                trailing: Wrap(
                  spacing: 8,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    if (u.isAdmin) Chip(label: Text(l.roleAdmin)),
                    if (u.totpEnabled)
                      Tooltip(
                        message: l.totpTitle,
                        child: const Icon(Icons.verified_user, size: 20),
                      ),
                    PopupMenuButton<VoidCallback>(
                      key: Key('admin.user.${u.id}'),
                      onSelected: (f) => f(),
                      itemBuilder: (_) => [
                        PopupMenuItem(
                          key: Key('admin.setPassword.${u.id}'),
                          value: () => _setPassword(context, u),
                          child: Text(l.adminSetPassword),
                        ),
                        if (u.totpEnabled)
                          PopupMenuItem(
                            key: Key('admin.resetTotp.${u.id}'),
                            value: () => _resetTotp(context, ref, u),
                            child: Text(l.adminResetTotp),
                          ),
                        if (u.id != ref.read(currentUserProvider)?.id)
                          PopupMenuItem(
                            key: Key('admin.deleteUser.${u.id}'),
                            value: () => _deleteUser(context, ref, u),
                            child: Text(l.adminDeleteUser),
                          ),
                      ],
                    ),
                  ],
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _CreateUserDialog extends ConsumerStatefulWidget {
  const _CreateUserDialog();

  @override
  ConsumerState<_CreateUserDialog> createState() => _CreateUserDialogState();
}

class _CreateUserDialogState extends ConsumerState<_CreateUserDialog> {
  final _formKey = GlobalKey<FormState>();
  final _email = TextEditingController();
  final _name = TextEditingController();
  final _password = TextEditingController();
  bool _admin = false;
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _email.dispose();
    _name.dispose();
    _password.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    if (!_formKey.currentState!.validate()) return;
    setState(() => _busy = true);
    try {
      await ref
          .read(apiProvider)
          .adminCreateUser(
            email: _email.text.trim(),
            password: _password.text,
            displayName: _name.text.trim(),
            admin: _admin,
          );
      if (mounted) Navigator.pop(context, true);
    } on ApiException catch (e) {
      if (mounted) setState(() => _error = describeError(context.l10n, e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    return AlertDialog(
      title: Text(l.createUser),
      content: Form(
        key: _formKey,
        child: SizedBox(
          width: 400,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              TextFormField(
                controller: _name,
                decoration: InputDecoration(labelText: l.displayNameLabel),
              ),
              const SizedBox(height: 12),
              TextFormField(
                controller: _email,
                decoration: InputDecoration(labelText: l.emailLabel),
                validator: (v) =>
                    (v == null || !v.contains('@')) ? l.emailInvalid : null,
              ),
              const SizedBox(height: 12),
              TextFormField(
                controller: _password,
                obscureText: true,
                decoration: InputDecoration(
                  labelText: l.passwordLabel,
                  helperText: l.passwordPolicy,
                ),
                validator: (v) =>
                    (v == null || v.length < 12) ? l.passwordPolicy : null,
              ),
              SwitchListTile(
                contentPadding: EdgeInsets.zero,
                title: Text(l.roleAdmin),
                value: _admin,
                onChanged: (v) => setState(() => _admin = v),
              ),
              if (_error != null)
                Text(
                  _error!,
                  style: TextStyle(color: Theme.of(context).colorScheme.error),
                ),
            ],
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context, false),
          child: Text(l.cancel),
        ),
        FilledButton(onPressed: _busy ? null : _submit, child: Text(l.create)),
      ],
    );
  }
}

/// Admin settings of one OAuth identity provider (Google or Microsoft).
class _OAuthTab extends ConsumerStatefulWidget {
  const _OAuthTab(this.idp);
  final OAuthIdp idp;

  @override
  ConsumerState<_OAuthTab> createState() => _OAuthTabState();
}

class _OAuthTabState extends ConsumerState<_OAuthTab> {
  final _clientId = TextEditingController();
  final _secret = TextEditingController();
  final _tenant = TextEditingController();
  bool get _ms => widget.idp == OAuthIdp.microsoft;
  bool _loaded = false;
  bool _busy = false;

  @override
  void dispose() {
    _clientId.dispose();
    _secret.dispose();
    _tenant.dispose();
    super.dispose();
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
      loading: () => const Center(child: LoadingIndicator()),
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
        return Center(
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 720),
            child: ListView(
              padding: const EdgeInsets.all(16),
              children: [
                ListTile(
                  leading: Icon(
                    cfg.configured
                        ? Icons.check_circle
                        : Icons.radio_button_unchecked,
                    color: cfg.configured
                        ? Theme.of(context).colorScheme.primary
                        : null,
                  ),
                  title: Text(switch ((_ms, cfg.configured)) {
                    (false, true) => l.googleConfigured,
                    (false, false) => l.googleNotConfigured,
                    (true, true) => l.microsoftConfigured,
                    (true, false) => l.microsoftNotConfigured,
                  }),
                ),
                const SizedBox(height: 8),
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
                      style: const TextStyle(fontFamily: 'monospace'),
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
                Align(
                  alignment: Alignment.centerRight,
                  child: FilledButton(
                    onPressed: _busy ? null : _save,
                    child: Text(l.save),
                  ),
                ),
              ],
            ),
          ),
        );
      },
    );
  }
}

Future<void> _setPassword(BuildContext context, Me u) async {
  final ok = await showDialog<bool>(
    context: context,
    builder: (_) => _SetPasswordDialog(user: u),
  );
  if (ok == true && context.mounted) {
    context.toasts.show(context.l10n.adminSetPasswordDone);
  }
}

Future<void> _deleteUser(BuildContext context, WidgetRef ref, Me u) async {
  final ok = await showDialog<bool>(
    context: context,
    builder: (_) => _DeleteUserDialog(user: u),
  );
  if (ok != true) return;
  ref.invalidate(adminUsersProvider);
  if (context.mounted) {
    context.toasts.show(context.l10n.adminDeleteUserDone(u.email));
  }
}

class _DeleteUserDialog extends ConsumerStatefulWidget {
  const _DeleteUserDialog({required this.user});
  final Me user;

  @override
  ConsumerState<_DeleteUserDialog> createState() => _DeleteUserDialogState();
}

class _DeleteUserDialogState extends ConsumerState<_DeleteUserDialog> {
  final _password = TextEditingController();
  String? _error;
  bool _busy = false;

  @override
  void dispose() {
    _password.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    final l = context.l10n;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await ref
          .read(apiProvider)
          .adminDeleteUser(widget.user.id, _password.text);
      if (mounted) Navigator.pop(context, true);
    } on ApiException catch (e) {
      if (!mounted) return;
      setState(
        () => _error = e is BadRequestException && e.message == 'wrong_password'
            ? l.wrongPassword
            : describeError(l, e),
      );
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    return AlertDialog(
      title: Text(l.adminDeleteUserTitle(widget.user.email)),
      content: SizedBox(
        width: 360,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(l.adminDeleteUserBody),
            const SizedBox(height: 16),
            TextField(
              key: const Key('admin.deleteUser.password'),
              controller: _password,
              obscureText: true,
              onChanged: (_) => setState(() {}),
              decoration: InputDecoration(
                labelText: l.adminDeleteUserPassword,
                errorText: _error,
              ),
            ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('admin.deleteUser.confirm'),
          style: FilledButton.styleFrom(
            backgroundColor: cs.error,
            foregroundColor: cs.onError,
          ),
          onPressed: _busy || _password.text.isEmpty ? null : _submit,
          child: Text(l.adminDeleteUser),
        ),
      ],
    );
  }
}

Future<void> _resetTotp(BuildContext context, WidgetRef ref, Me u) async {
  final l = context.l10n;
  final ok = await showDialog<bool>(
    context: context,
    builder: (ctx) => AlertDialog(
      title: Text(l.adminResetTotp),
      content: Text(l.adminResetTotpBody(u.email)),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(ctx, false),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('admin.resetTotp.confirm'),
          onPressed: () => Navigator.pop(ctx, true),
          child: Text(l.adminResetTotp),
        ),
      ],
    ),
  );
  if (ok != true) return;
  try {
    await ref.read(apiProvider).adminResetTotp(u.id);
    ref.invalidate(adminUsersProvider);
    if (context.mounted) {
      context.toasts.show(l.adminResetTotpDone);
    }
  } on ApiException catch (e) {
    if (context.mounted) {
      context.toasts.error(describeError(l, e));
    }
  }
}

class _SetPasswordDialog extends ConsumerStatefulWidget {
  const _SetPasswordDialog({required this.user});
  final Me user;

  @override
  ConsumerState<_SetPasswordDialog> createState() => _SetPasswordDialogState();
}

class _SetPasswordDialogState extends ConsumerState<_SetPasswordDialog> {
  final _form = GlobalKey<FormState>();
  final _password = TextEditingController();
  String? _error;
  bool _busy = false;

  @override
  void dispose() {
    _password.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    if (!_form.currentState!.validate()) return;
    final l = context.l10n;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await ref
          .read(apiProvider)
          .adminSetPassword(widget.user.id, _password.text);
      if (mounted) Navigator.pop(context, true);
    } on ApiException catch (e) {
      setState(
        () =>
            _error = e is BadRequestException ? e.message : describeError(l, e),
      );
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    return AlertDialog(
      title: Text(l.adminSetPassword),
      content: SizedBox(
        width: 360,
        child: Form(
          key: _form,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(l.adminSetPasswordBody(widget.user.email)),
              const SizedBox(height: 8),
              TextFormField(
                key: const Key('admin.setPassword.field'),
                controller: _password,
                autofocus: true,
                decoration: InputDecoration(
                  labelText: l.passwordNew,
                  errorText: _error,
                ),
                validator: (v) =>
                    (v ?? '').length < 12 ? l.passwordTooShort(12) : null,
                onFieldSubmitted: (_) => _submit(),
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
          key: const Key('admin.setPassword.confirm'),
          onPressed: _busy ? null : _submit,
          child: Text(l.adminSetPassword),
        ),
      ],
    );
  }
}

class _BackupsTab extends ConsumerStatefulWidget {
  const _BackupsTab();

  @override
  ConsumerState<_BackupsTab> createState() => _BackupsTabState();
}

class _BackupsTabState extends ConsumerState<_BackupsTab> {
  bool _busy = false;

  Future<void> _backupNow() async {
    final l = context.l10n;
    final toasts = context.toasts;
    setState(() => _busy = true);
    try {
      await ref.read(apiProvider).adminBackupNow();
      ref.invalidate(adminBackupsProvider);
      toasts.show(l.backupDone);
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _download(BackupInfo b) async {
    final l = context.l10n;
    final toasts = context.toasts;
    try {
      final bytes = await ref.read(apiProvider).adminBackupBytes(b.name);
      final path = await saveBytes(b.name, bytes);
      toasts.show(path == null ? l.downloadStarted : l.savedTo(path));
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    } catch (_) {
      toasts.error(l.errorUnexpected);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final theme = Theme.of(context);
    final locale = Localizations.localeOf(context).toLanguageTag();
    final async = ref.watch(adminBackupsProvider);
    return async.when(
      loading: () => const Center(child: LoadingIndicator()),
      error: (e, _) => Center(child: Text(describeError(l, e))),
      data: (st) => Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 760),
          child: ListView(
            padding: const EdgeInsets.all(16),
            children: [
              Text(l.backupsIntro, style: theme.textTheme.bodyMedium),
              const SizedBox(height: 16),
              Card.outlined(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    ListTile(
                      leading: Icon(
                        st.intervalHours > 0
                            ? Icons.schedule
                            : Icons.warning_amber_rounded,
                        color: st.intervalHours > 0
                            ? null
                            : theme.colorScheme.error,
                      ),
                      title: Text(
                        st.intervalHours > 0
                            ? l.backupsSchedule(st.intervalHours, st.keep)
                            : l.backupsOff,
                      ),
                      subtitle: SelectableText(l.backupsFolder(st.dir)),
                    ),
                    Padding(
                      padding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
                      child: Align(
                        alignment: AlignmentDirectional.centerStart,
                        child: FilledButton.tonalIcon(
                          key: const Key('admin.backupNow'),
                          onPressed: _busy ? null : _backupNow,
                          icon: _busy
                              ? const SizedBox.square(
                                  dimension: 18,
                                  child: CircularProgressIndicator(
                                    strokeWidth: 2,
                                  ),
                                )
                              : const Icon(Icons.backup_outlined),
                          label: Text(l.backupNow),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 16),
              if (st.canCopy) ...[
                BackupCopyCard(copy: st.copy),
                const SizedBox(height: 16),
              ],
              if (st.backups.isEmpty)
                Padding(
                  padding: const EdgeInsets.all(24),
                  child: Center(child: Text(l.backupsEmpty)),
                )
              else
                Card.outlined(
                  clipBehavior: Clip.antiAlias,
                  child: Column(
                    children: [
                      for (final b in st.backups)
                        ListTile(
                          key: Key('admin.backup.${b.name}'),
                          leading: Icon(switch (b.tag) {
                            'manual' => Icons.touch_app_outlined,
                            'pre-migrate' => Icons.upgrade,
                            _ => Icons.schedule,
                          }),
                          title: Text(
                            formatFullDate(b.createdAt, locale: locale),
                          ),
                          subtitle: Text(
                            '${switch (b.tag) {
                              'manual' => l.backupKindManual,
                              'pre-migrate' => l.backupKindUpgrade,
                              _ => l.backupKindScheduled,
                            }} · ${_size(b.size)}',
                          ),
                          trailing: IconButton(
                            key: Key('admin.backup.${b.name}.download'),
                            tooltip: l.backupDownload,
                            icon: const Icon(Icons.download),
                            onPressed: () => _download(b),
                          ),
                        ),
                    ],
                  ),
                ),
              const SizedBox(height: 16),
              Text(
                l.backupRestoreHint,
                style: theme.textTheme.bodySmall?.copyWith(
                  color: theme.colorScheme.onSurfaceVariant,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

String _size(int bytes) {
  if (bytes < 1024) return '$bytes B';
  if (bytes < 1024 * 1024) return '${(bytes / 1024).toStringAsFixed(0)} KB';
  return '${(bytes / 1024 / 1024).toStringAsFixed(1)} MB';
}
