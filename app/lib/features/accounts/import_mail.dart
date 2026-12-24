import 'dart:typed_data';

import 'package:file_picker/file_picker.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_client.dart';
import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/files/mbox.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../mail/mail_controllers.dart';
import 'folders.dart';

/// A file on the device that is read piece by piece.
class MailFile {
  const MailFile(this.name, this.size, this.read);
  final String name;
  final int size;
  final Future<Uint8List> Function(int start, int end) read;
}

final mailFilePickerProvider = Provider<Future<List<MailFile>> Function()>(
  (ref) => _pick,
);

Future<List<MailFile>> _pick() async {
  // Any kind: mbox files often have no ending.
  final files = await FilePicker.pickFiles();
  return [
    for (final f in files)
      MailFile(f.name, await f.xFile.length(), (start, end) async {
        final b = BytesBuilder(copy: false);
        await f.xFile.openRead(start, end).forEach(b.add);
        return b.takeBytes();
      }),
  ];
}

/// How long to wait before a message is handed in again.
final importWaitsProvider = Provider<List<Duration>>(
  (ref) => const [
    Duration(seconds: 2),
    Duration(seconds: 10),
    Duration(seconds: 30),
    Duration(seconds: 60),
  ],
);

/// Adds the mail of files to a folder of the account.
Future<void> importMail(BuildContext context, Account account) =>
    showDialog<void>(
      context: context,
      barrierDismissible: false,
      builder: (_) => _ImportDialog(account),
    );

class _ImportDialog extends ConsumerStatefulWidget {
  const _ImportDialog(this.account);
  final Account account;

  @override
  ConsumerState<_ImportDialog> createState() => _ImportDialogState();
}

class _ImportDialogState extends ConsumerState<_ImportDialog> {
  String? _folder;
  bool _busy = false;
  bool _stop = false;
  bool _done = false;
  double _progress = 0;
  int _added = 0, _present = 0, _failed = 0;
  String? _error;

  @override
  void dispose() {
    _stop = true;
    super.dispose();
  }

  Future<void> _start(String folder) async {
    final l = context.l10n;
    final api = ref.read(apiProvider);
    final waits = ref.read(importWaitsProvider);
    final List<MailFile> files;
    try {
      files = await ref.read(mailFilePickerProvider)();
    } on Exception {
      if (mounted) setState(() => _error = l.errorUnexpected);
      return;
    }
    if (files.isEmpty || !mounted) return;
    setState(() {
      _busy = true;
      _stop = _done = false;
      _progress = 0;
      _added = _present = _failed = 0;
      _error = null;
    });
    final total = files.fold(0, (n, f) => n + f.size);
    var before = 0;
    var notMail = 0;
    String? error;
    try {
      for (final f in files) {
        await for (final m in splitMail(f.read, f.size)) {
          if (_stop) break;
          final bytes = m.bytes;
          var result = '';
          if (bytes != null) {
            try {
              result = await _handIn(api, waits, folder, bytes);
            } on BadRequestException catch (e) {
              if (e.message == 'import_unsupported') rethrow;
              if (e.message == 'not_mail') notMail++;
            } on TooLargeException {
              // Counted below.
            }
          }
          if (!mounted) break;
          setState(() {
            switch (result) {
              case 'added':
                _added++;
              case 'present':
                _present++;
              case '':
                _failed++;
            }
            if (total > 0) _progress = (before + m.end) / total;
          });
        }
        if (_stop) break;
        before += f.size;
      }
      if (_failed > 0 && notMail == _failed && _added + _present == 0) {
        error = l.importNoMail;
      }
    } on BadRequestException {
      error = l.importUnsupported;
    } on NotFoundException {
      error = l.featureNotOnServer;
    } on ApiException catch (e) {
      error = _stop ? null : '${describeError(l, e)}\n${l.importBroke}';
    } catch (_) {
      // The file is gone or cannot be read.
      error = '${l.errorUnexpected}\n${l.importBroke}';
    }
    if (_added > 0) {
      // Else it comes in with the next one.
      api.syncAccount(widget.account.id).ignore();
    }
    if (!mounted) return;
    setState(() {
      _busy = false;
      _done = error == null || _added + _present > 0;
      _error = error;
    });
  }

  /// Again after a while when the server or the provider is not there.
  Future<String> _handIn(
    MailmuxApi api,
    List<Duration> waits,
    String folder,
    Uint8List bytes,
  ) async {
    for (var i = 0; ; i++) {
      try {
        return await api.importMessage(widget.account.id, folder, bytes);
      } on ApiException catch (e) {
        final again =
            e is NetworkException ||
            e is UpstreamException ||
            e is RateLimitedException ||
            e is ServerException;
        if (!again || _stop || i >= waits.length) rethrow;
        await Future<void>.delayed(waits[i]);
        if (_stop) rethrow;
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final folders = [
      for (final m in ref.watch(mailboxesProvider).value ?? const <Mailbox>[])
        if (m.accountId == widget.account.id &&
            m.selectable &&
            m.role != 'drafts')
          m,
    ];
    final folder =
        _folder ?? folders.where((m) => m.role == 'archive').firstOrNull?.id;
    return PopScope(
      canPop: !_busy,
      child: AlertDialog(
        title: Text(l.importMail),
        scrollable: true,
        content: SizedBox(
          width: 480,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: 16,
            children: [
              if (!_busy) Text(l.importMailBody),
              DropdownButtonFormField<String>(
                // Made anew when a folder is added: it takes its value once.
                key: Key('import.folder.${folders.length}.$folder'),
                isExpanded: true,
                initialValue: folders.any((m) => m.id == folder)
                    ? folder
                    : null,
                decoration: InputDecoration(labelText: l.importInto),
                items: [
                  for (final m in folders)
                    DropdownMenuItem(
                      value: m.id,
                      child: Text(m.name, overflow: TextOverflow.ellipsis),
                    ),
                ],
                onChanged: _busy ? null : (v) => setState(() => _folder = v),
              ),
              if (!_busy && hasFolders(widget.account))
                Align(
                  alignment: AlignmentDirectional.centerStart,
                  child: TextButton.icon(
                    key: const Key('import.newFolder'),
                    onPressed: () async {
                      final m = await editFolder(context, widget.account);
                      if (m != null && mounted) setState(() => _folder = m.id);
                    },
                    icon: const Icon(Icons.create_new_folder_outlined),
                    label: Text(l.folderNew),
                  ),
                ),
              if (_busy) ...[
                LinearProgressIndicator(value: _progress),
                Text(l.importRunning),
              ],
              if (_busy || _done)
                Text(
                  [
                    l.importAdded(_added),
                    if (_present > 0) l.importPresent(_present),
                    if (_failed > 0) l.importFailed(_failed),
                  ].join('\n'),
                  key: const Key('import.result'),
                ),
              if (_error case final e?)
                Text(
                  e,
                  style: TextStyle(color: Theme.of(context).colorScheme.error),
                ),
            ],
          ),
        ),
        actions: _busy
            ? [
                TextButton(
                  key: const Key('import.stop'),
                  onPressed: _stop ? null : () => setState(() => _stop = true),
                  child: Text(l.importStop),
                ),
              ]
            : [
                TextButton(
                  onPressed: () => Navigator.pop(context),
                  child: Text(_done ? l.close : l.cancel),
                ),
                FilledButton(
                  key: const Key('import.start'),
                  onPressed: folder == null ? null : () => _start(folder),
                  child: Text(l.importChoose),
                ),
              ],
      ),
    );
  }
}
