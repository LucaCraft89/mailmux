import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import 'admin_screen.dart';

/// Why copying a backup does not work, from the server's code.
String _why(AppLocalizations l, String code) => switch (code) {
  'copy_url' => l.backupCopyBadUrl,
  'copy_auth' => l.backupCopyAuth,
  'copy_unreachable' => l.backupCopyUnreachable,
  'copy_not_found' => l.backupCopyNotFound,
  _ => l.backupCopyRefused(code.split(': ').last),
};

/// Where backups are copied to, and whether that works.
class BackupCopyCard extends ConsumerWidget {
  const BackupCopyCard({super.key, required this.copy});
  final BackupCopy? copy;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final locale = Localizations.localeOf(context).toLanguageTag();
    final c = copy;
    final error = c?.error;
    return Card.outlined(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          ListTile(
            leading: Icon(
              error != null
                  ? Icons.error_outline
                  : c == null
                  ? Icons.cloud_off_outlined
                  : Icons.cloud_done_outlined,
              color: error == null ? null : cs.error,
            ),
            title: Text(c == null ? l.backupCopyOff : l.backupCopyOn),
            subtitle: c == null
                ? Text(l.backupCopyIntro)
                : Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      SelectableText(c.url),
                      Text(
                        c.lastOk == null
                            ? l.backupCopyNone
                            : l.backupCopyLast(
                                formatFullDate(c.lastOk!, locale: locale),
                              ),
                      ),
                      if (error != null)
                        Text(
                          _why(l, error),
                          key: const Key('admin.backupCopy.error'),
                          style: TextStyle(color: cs.error),
                        ),
                    ],
                  ),
          ),
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
            child: Align(
              alignment: AlignmentDirectional.centerStart,
              child: OutlinedButton(
                key: const Key('admin.backupCopy.edit'),
                onPressed: () => showDialog<void>(
                  context: context,
                  builder: (_) => _CopyDialog(copy: c),
                ),
                child: Text(c == null ? l.backupCopySetUp : l.backupCopyChange),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

class _CopyDialog extends ConsumerStatefulWidget {
  const _CopyDialog({required this.copy});
  final BackupCopy? copy;

  @override
  ConsumerState<_CopyDialog> createState() => _CopyDialogState();
}

class _CopyDialogState extends ConsumerState<_CopyDialog> {
  late bool _s3 = widget.copy?.s3 ?? false;
  late final _url = TextEditingController(text: widget.copy?.url);
  late final _user = TextEditingController(text: widget.copy?.username);
  late final _region = TextEditingController(text: widget.copy?.region);
  final _secret = TextEditingController();
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    for (final c in [_url, _user, _region, _secret]) {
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
      ref.invalidate(adminBackupsProvider);
      toasts.show(done);
      if (mounted) Navigator.pop(context);
    } on ApiException catch (e) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _error = e is BadRequestException
            ? _why(l, e.message)
            : describeError(l, e);
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final api = ref.watch(apiProvider);
    const gap = SizedBox(height: 12);
    return AlertDialog(
      title: Text(l.backupCopyTitle),
      content: SizedBox(
        width: 460,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              SegmentedButton<bool>(
                segments: const [
                  ButtonSegment(value: false, label: Text('WebDAV')),
                  ButtonSegment(value: true, label: Text('S3')),
                ],
                selected: {_s3},
                onSelectionChanged: (v) => setState(() => _s3 = v.first),
              ),
              gap,
              TextField(
                key: const Key('admin.backupCopy.url'),
                controller: _url,
                keyboardType: TextInputType.url,
                autocorrect: false,
                decoration: InputDecoration(
                  labelText: _s3 ? l.backupCopyBucket : l.backupCopyFolder,
                  hintText: _s3 ? 'https://s3.example.com/bucket' : 'https://cloud.example.com/remote.php/dav/files/me/Mailmux',
                  helperText: _s3 ? null : l.backupCopyFolderHelp,
                  helperMaxLines: 3,
                ),
              ),
              gap,
              TextField(
                key: const Key('admin.backupCopy.user'),
                controller: _user,
                autocorrect: false,
                decoration: InputDecoration(
                  labelText: _s3 ? l.backupCopyKeyId : l.usernameLabel,
                ),
              ),
              gap,
              TextField(
                key: const Key('admin.backupCopy.secret'),
                controller: _secret,
                obscureText: true,
                decoration: InputDecoration(
                  labelText: _s3 ? l.backupCopySecretKey : l.password,
                  helperText: widget.copy == null ? null : l.backupCopyKeep,
                  helperMaxLines: 2,
                ),
              ),
              if (_s3) ...[
                gap,
                TextField(
                  key: const Key('admin.backupCopy.region'),
                  controller: _region,
                  autocorrect: false,
                  decoration: InputDecoration(
                    labelText: l.backupCopyRegion,
                    hintText: 'us-east-1',
                  ),
                ),
              ],
              if (_error case final e?) ...[
                gap,
                Text(
                  e,
                  key: const Key('admin.backupCopy.dialogError'),
                  style: TextStyle(color: Theme.of(context).colorScheme.error),
                ),
              ],
            ],
          ),
        ),
      ),
      actions: [
        if (widget.copy != null)
          TextButton(
            key: const Key('admin.backupCopy.stop'),
            onPressed: _busy
                ? null
                : () => _run(api.adminStopBackupCopy, l.backupCopyStopped),
            child: Text(l.backupCopyStop),
          ),
        TextButton(
          onPressed: _busy ? null : () => Navigator.pop(context),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('admin.backupCopy.save'),
          onPressed: _busy
              ? null
              : () => _run(
                  () => api.adminSetBackupCopy(
                    s3: _s3,
                    url: _url.text.trim(),
                    username: _user.text.trim(),
                    secret: _secret.text,
                    region: _region.text.trim(),
                  ),
                  l.saved,
                ),
          child: Text(l.save),
        ),
      ],
    );
  }
}
