import 'dart:async';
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

/// Small copies of attached pictures, by message and part; kept for a while
/// so that going back and forth between conversations loads them once.
final thumbnailProvider = FutureProvider.autoDispose
    .family<Uint8List, (String, int)>((ref, p) async {
      final bytes = await ref
          .watch(apiProvider)
          .attachmentThumbnail(p.$1, p.$2);
      final link = ref.keepAlive();
      final timer = Timer(const Duration(minutes: 10), link.close);
      ref.onDispose(timer.cancel);
      return bytes;
    }, retry: (_, _) => null);

/// Pictures shown as such; the others of a long list are chips.
const _maxTiles = 12;

String fileSize(int bytes) {
  if (bytes < 1024) return '$bytes B';
  if (bytes < 1024 * 1024) return '${(bytes / 1024).toStringAsFixed(0)} KB';
  return '${(bytes / 1024 / 1024).toStringAsFixed(1)} MB';
}

/// Saves a file of a message; [context] is that of the button: the message
/// may have gone from below a page with its files. Asks first when the scanner finds a virus.
Future<void> downloadAttachment(
  BuildContext context,
  String messageId,
  AttachmentInfo a,
) async {
  final l = context.l10n;
  final toasts = context.toasts;
  final api = ProviderScope.containerOf(
    context,
    listen: false,
  ).read(apiProvider);
  try {
    Uint8List bytes;
    try {
      bytes = await api.attachment(messageId, a.partIndex);
    } on ConflictException {
      // The server checks again: it may know more viruses by now.
      if (!context.mounted) return;
      final sure = await showDialog<bool>(
        context: context,
        builder: (_) => _InfectedDialog(fileName(l, a)),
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

/// Saves [files] of a message as one zip file.
Future<void> downloadAll(
  BuildContext context,
  String messageId,
  List<AttachmentInfo> files,
) async {
  final l = context.l10n;
  final toasts = context.toasts;
  final api = ProviderScope.containerOf(
    context,
    listen: false,
  ).read(apiProvider);
  try {
    final zip = await api.attachmentsZip(messageId, [
      for (final a in files) a.partIndex,
    ]);
    final path = await saveBytes('${l.attachments}.zip', zip);
    toasts.show(path == null ? l.downloadStarted : l.savedTo(path));
  } on ConflictException {
    toasts.error(l.virusFound);
  } on ApiException catch (e) {
    toasts.error(describeError(l, e));
  } catch (_) {
    toasts.error(l.errorUnexpected);
  }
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

  void _open(BuildContext context, WidgetRef ref, AttachmentInfo a) {
    final shown = files.where((f) => previewKind(f) != null).toList();
    Navigator.of(context).push(
      MaterialPageRoute<void>(
        fullscreenDialog: true,
        builder: (_) => AttachmentViewer(
          messageId: messageId,
          files: shown,
          start: shown.indexOf(a),
          onDownload: (context, file) =>
              downloadAttachment(context, messageId, file),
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
    final pictures = files
        .where(
          (a) =>
              previewKind(a) == PreviewKind.image &&
              found[a.partIndex]?.virus == null,
        )
        .take(_maxTiles)
        .toList();
    final good = [
      for (final a in files)
        if (found[a.partIndex]?.virus == null) a,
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
                                '${fileName(l, a)}: $virus',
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
        if (pictures.isNotEmpty)
          Padding(
            padding: EdgeInsets.only(bottom: files.length > 1 ? 8 : 0),
            child: Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                for (final a in pictures)
                  _PictureTile(
                    messageId: messageId,
                    file: a,
                    onTap: () => _open(context, ref, a),
                  ),
              ],
            ),
          ),
        Wrap(
          spacing: 8,
          runSpacing: 8,
          children: [
            for (final a in files)
              if (pictures.contains(a))
                ...[]
              else if (found[a.partIndex]?.virus != null)
                ActionChip(
                  avatar: Icon(
                    Icons.bug_report_outlined,
                    size: 18,
                    color: cs.error,
                  ),
                  label: Text(
                    '${fileName(l, a)} · ${fileSize(a.size)}',
                    style: TextStyle(color: cs.error),
                  ),
                  side: BorderSide(color: cs.error),
                  tooltip: l.virusFound,
                  onPressed: () => downloadAttachment(context, messageId, a),
                )
              else
                ActionChip(
                  avatar: Icon(switch (previewKind(a)) {
                    PreviewKind.image => Icons.image_outlined,
                    PreviewKind.pdf => Icons.picture_as_pdf_outlined,
                    PreviewKind.text ||
                    PreviewKind.office => Icons.description_outlined,
                    PreviewKind.mail => Icons.mail_outline,
                    null => Icons.download,
                  }, size: 18),
                  label: Text('${fileName(l, a)} · ${fileSize(a.size)}'),
                  tooltip: previewKind(a) == null
                      ? l.download
                      : l.attachmentOpen,
                  onPressed: () => previewKind(a) == null
                      ? downloadAttachment(context, messageId, a)
                      : _open(context, ref, a),
                ),
            if (good.length > 1)
              ActionChip(
                key: Key('files.all.$messageId'),
                avatar: const Icon(Icons.folder_zip_outlined, size: 18),
                label: Text(l.downloadAll),
                onPressed: () => downloadAll(context, messageId, good),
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

class _PictureTile extends ConsumerWidget {
  const _PictureTile({
    required this.messageId,
    required this.file,
    required this.onTap,
  });
  final String messageId;
  final AttachmentInfo file;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final t = Theme.of(context);
    final cs = t.colorScheme;
    final name = fileName(l, file);
    final bytes = ref
        .watch(thumbnailProvider((messageId, file.partIndex)))
        .value;
    final icon = Icon(Icons.image_outlined, color: cs.onSurfaceVariant);
    return Tooltip(
      message: '$name · ${fileSize(file.size)}',
      excludeFromSemantics: true,
      child: Material(
        key: Key('picture.${file.partIndex}'),
        color: cs.surfaceContainerHigh,
        borderRadius: Corners.of(context, 12),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onTap,
          child: SizedBox(
            width: 132,
            child: Column(
              children: [
                SizedBox(
                  width: 132,
                  height: 96,
                  child: bytes == null
                      ? icon
                      : Image.memory(
                          bytes,
                          fit: BoxFit.cover,
                          excludeFromSemantics: true,
                          errorBuilder: (_, _, _) => icon,
                        ),
                ),
                Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 8,
                    vertical: 6,
                  ),
                  child: Text(
                    name,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: t.textTheme.bodySmall,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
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

/// The files of a message that its text does not show already.
List<AttachmentInfo> shownFiles(List<AttachmentInfo> all) =>
    all.where((a) => !a.inBody && (!a.isInline || a.filename != null)).toList();

/// What to call a file: its name, or what the parts of a bounce are.
String fileName(AppLocalizations l, AttachmentInfo a) =>
    a.filename ??
    switch (a.contentType) {
      'message/delivery-status' => l.partReport,
      'message/rfc822' || 'text/rfc822-headers' => l.partMessage,
      _ => l.attachmentUnnamed,
    };
