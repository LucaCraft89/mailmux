import 'dart:typed_data';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/files/file_saver.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../theme/theme_settings.dart' show Corners;
import 'attachment_viewer.dart';

/// What the server's virus scanner says, by the attachment's part.
final virusScanProvider = FutureProvider.autoDispose
    .family<Map<int, FileCheck>, String>(
      (ref, id) => ref.watch(apiProvider).scanAttachments(id),
    );

String fileSize(int bytes) {
  if (bytes < 1024) return '$bytes B';
  if (bytes < 1024 * 1024) return '${(bytes / 1024).toStringAsFixed(0)} KB';
  return '${(bytes / 1024 / 1024).toStringAsFixed(1)} MB';
}

/// The files of a message, to look at or download, and whether they hold a virus.
class AttachmentChips extends ConsumerWidget {
  const AttachmentChips({
    super.key,
    required this.messageId,
    required this.files,
    required this.scanned,
  });

  final String messageId;
  final List<AttachmentInfo> files;

  /// Whether the server has a virus scanner.
  final bool scanned;

  Future<void> _download(
    BuildContext context,
    WidgetRef ref,
    AttachmentInfo a,
  ) async {
    final l = context.l10n;
    final toasts = context.toasts;
    final api = ref.read(apiProvider);
    try {
      Uint8List bytes;
      try {
        bytes = await api.attachment(messageId, a.partIndex);
      } on ConflictException {
        // The server checks again: it may know more viruses by now.
        if (!context.mounted) return;
        final sure = await showDialog<bool>(
          context: context,
          builder: (_) => _InfectedDialog(a.filename ?? l.attachmentUnnamed),
        );
        if (sure != true) return;
        bytes = await api.attachment(messageId, a.partIndex, infected: true);
      }
      final path = await saveBytes(a.filename ?? 'attachment', bytes);
      toasts.show(path == null ? l.downloadStarted : l.savedTo(path));
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    } catch (_) {
      toasts.error(l.errorUnexpected);
    }
  }

  void _open(BuildContext context, WidgetRef ref, AttachmentInfo a) {
    final shown = files.where((f) => previewKind(f) != null).toList();
    Navigator.of(context).push(
      MaterialPageRoute<void>(
        fullscreenDialog: true,
        builder: (_) => AttachmentViewer(
          messageId: messageId,
          files: shown,
          start: shown.indexOf(a),
          onDownload: (context, file) => _download(context, ref, file),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final t = Theme.of(context);
    final cs = t.colorScheme;
    final scan = scanned ? ref.watch(virusScanProvider(messageId)) : null;
    final found = scan?.value ?? const <int, FileCheck>{};
    final bad = [
      for (final a in files)
        if (found[a.partIndex]?.virus case final virus?) (a, virus),
    ];
    final unchecked = files.any((a) => found[a.partIndex]?.checked == false);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        if (bad.isNotEmpty)
          Padding(
            padding: const EdgeInsets.only(bottom: 8),
            child: Material(
              key: Key('viruses.$messageId'),
              color: cs.errorContainer,
              borderRadius: Corners.of(context, 12),
              child: Padding(
                padding: const EdgeInsets.all(12),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Icon(
                      Icons.bug_report_outlined,
                      size: 22,
                      color: cs.onErrorContainer,
                    ),
                    const SizedBox(width: 10),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            l.virusFound,
                            style: t.textTheme.titleSmall?.copyWith(
                              color: cs.onErrorContainer,
                            ),
                          ),
                          const SizedBox(height: 2),
                          Text(
                            [
                              for (final (a, virus) in bad)
                                '${a.filename ?? l.attachmentUnnamed}: $virus',
                              l.virusFoundHint,
                            ].join('\n'),
                            style: t.textTheme.bodySmall?.copyWith(
                              color: cs.onErrorContainer,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        Wrap(
          spacing: 8,
          runSpacing: 8,
          children: [
            for (final a in files)
              if (found[a.partIndex]?.virus != null)
                ActionChip(
                  avatar: Icon(
                    Icons.bug_report_outlined,
                    size: 18,
                    color: cs.error,
                  ),
                  label: Text(
                    '${a.filename ?? l.attachmentUnnamed} · ${fileSize(a.size)}',
                    style: TextStyle(color: cs.error),
                  ),
                  side: BorderSide(color: cs.error),
                  tooltip: l.virusFound,
                  onPressed: () => _download(context, ref, a),
                )
              else
                ActionChip(
                  avatar: Icon(switch (previewKind(a)) {
                    PreviewKind.image => Icons.image_outlined,
                    PreviewKind.pdf => Icons.picture_as_pdf_outlined,
                    PreviewKind.text ||
                    PreviewKind.office => Icons.description_outlined,
                    null => Icons.download,
                  }, size: 18),
                  label: Text(
                    '${a.filename ?? l.attachmentUnnamed} · ${fileSize(a.size)}',
                  ),
                  tooltip: previewKind(a) == null
                      ? l.download
                      : l.attachmentOpen,
                  onPressed: () => previewKind(a) == null
                      ? _download(context, ref, a)
                      : _open(context, ref, a),
                ),
          ],
        ),
        if (scan != null && !scan.hasError && bad.length < files.length)
          Padding(
            padding: const EdgeInsets.only(top: 4),
            child: Text(
              scan.isLoading
                  ? l.virusChecking
                  : unchecked
                  ? l.virusUnchecked
                  : bad.isEmpty
                  ? l.virusNone
                  : l.virusNoneOthers,
              style: t.textTheme.bodySmall?.copyWith(
                color: cs.onSurfaceVariant,
              ),
            ),
          ),
      ],
    );
  }
}

class _InfectedDialog extends StatelessWidget {
  const _InfectedDialog(this.name);
  final String name;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    return AlertDialog(
      icon: Icon(Icons.bug_report_outlined, color: cs.error),
      title: Text(l.virusFound),
      content: Text(l.virusDownloadAsk(name)),
      actions: [
        TextButton(
          key: const Key('virus.download'),
          style: TextButton.styleFrom(foregroundColor: cs.error),
          onPressed: () => Navigator.of(context).pop(true),
          child: Text(l.virusDownloadAnyway),
        ),
        FilledButton(
          onPressed: () => Navigator.of(context).pop(false),
          child: Text(l.cancel),
        ),
      ],
    );
  }
}
