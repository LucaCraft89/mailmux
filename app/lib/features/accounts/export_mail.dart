import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/files/file_saver.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../mail/mail_controllers.dart';

/// Downloads the mail of an account, or of one folder, as one file.
Future<void> exportMail(BuildContext context, Account account) =>
    showDialog<void>(context: context, builder: (_) => _ExportDialog(account));

class _ExportDialog extends ConsumerStatefulWidget {
  const _ExportDialog(this.account);
  final Account account;

  @override
  ConsumerState<_ExportDialog> createState() => _ExportDialogState();
}

class _ExportDialogState extends ConsumerState<_ExportDialog> {
  String? _folder;
  bool _busy = false;
  Object? _error;

  Future<void> _export() async {
    final l = context.l10n;
    final toasts = context.toasts;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final api = ref.read(apiProvider);
      final e = await api.exportMail(widget.account.id, mailboxId: _folder);
      if (e.messages == 0) {
        toasts.show(l.exportEmpty);
      } else if (await downloadFrom(e.url)) {
        toasts.show(l.exportStarted(e.messages));
      } else {
        toasts.error(l.errorUnexpected);
      }
      if (mounted) Navigator.pop(context);
    } on ApiException catch (e) {
      if (mounted) {
        setState(() {
          _busy = false;
          _error = e;
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final folders = [
      for (final m in ref.watch(mailboxesProvider).value ?? const <Mailbox>[])
        if (m.accountId == widget.account.id && m.selectable) m,
    ];
    return AlertDialog(
      title: Text(l.exportMail),
      scrollable: true,
      content: SizedBox(
        width: 480,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: 16,
          children: [
            Text(l.exportMailBody),
            DropdownButtonFormField<String?>(
              key: const Key('export.folder'),
              isExpanded: true,
              initialValue: _folder,
              decoration: InputDecoration(labelText: l.exportWhat),
              items: [
                DropdownMenuItem(child: Text(l.exportEverything)),
                for (final m in folders)
                  DropdownMenuItem(
                    value: m.id,
                    child: Text(m.name, overflow: TextOverflow.ellipsis),
                  ),
              ],
              onChanged: _busy ? null : (v) => setState(() => _folder = v),
            ),
            if (_error case final e?)
              Text(
                e is NotFoundException
                    ? l.featureNotOnServer
                    : describeError(l, e),
                style: TextStyle(color: Theme.of(context).colorScheme.error),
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
          key: const Key('export.start'),
          onPressed: _busy ? null : _export,
          child: Text(l.exportStart),
        ),
      ],
    );
  }
}
