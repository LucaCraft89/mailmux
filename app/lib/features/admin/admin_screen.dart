import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';

final adminUsersProvider = FutureProvider.autoDispose<List<Me>>(
  (ref) => ref.watch(apiProvider).adminUsers(),
);
final adminGoogleProvider = FutureProvider.autoDispose<GoogleOAuthAdminConfig>(
  (ref) => ref.watch(apiProvider).adminGoogleOAuth(),
);

class AdminScreen extends ConsumerWidget {
  const AdminScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    return DefaultTabController(
      length: 2,
      child: Scaffold(
        appBar: AppBar(
          title: Text(l.admin),
          bottom: TabBar(
            tabs: [
              Tab(text: l.users),
              Tab(text: l.googleOAuth),
            ],
          ),
        ),
        body: const TabBarView(children: [_UsersTab(), _GoogleTab()]),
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
                  children: [
                    if (u.isAdmin) Chip(label: Text(l.roleAdmin)),
                    if (u.totpEnabled)
                      Chip(
                        avatar: const Icon(Icons.verified_user, size: 16),
                        label: Text(l.totpTitle),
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

class _GoogleTab extends ConsumerStatefulWidget {
  const _GoogleTab();

  @override
  ConsumerState<_GoogleTab> createState() => _GoogleTabState();
}

class _GoogleTabState extends ConsumerState<_GoogleTab> {
  final _clientId = TextEditingController();
  final _secret = TextEditingController();
  bool _loaded = false;
  bool _busy = false;

  @override
  void dispose() {
    _clientId.dispose();
    _secret.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    final l = context.l10n;
    setState(() => _busy = true);
    try {
      await ref
          .read(apiProvider)
          .adminSetGoogleOAuth(
            clientId: _clientId.text.trim(),
            clientSecret: _secret.text.trim(),
          );
      _secret.clear();
      ref.invalidate(adminGoogleProvider);
      if (mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(SnackBar(content: Text(l.saved)));
      }
    } on ApiException catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(SnackBar(content: Text(describeError(l, e))));
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final async = ref.watch(adminGoogleProvider);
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
                  title: Text(
                    cfg.configured ? l.googleConfigured : l.googleNotConfigured,
                  ),
                ),
                const SizedBox(height: 8),
                Text(l.googleRedirectHelp),
                const SizedBox(height: 8),
                Card.filled(
                  child: ListTile(
                    title: Text(l.redirectUri),
                    subtitle: SelectableText(
                      cfg.redirectUri.isEmpty
                          ? l.redirectUriMissing
                          : cfg.redirectUri,
                      key: const Key('admin.redirectUri'),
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
