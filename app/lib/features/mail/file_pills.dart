import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../l10n/l10n.dart';
import 'attachment_viewer.dart';
import 'attachments.dart';

/// The icon for a kind of file, see [AttachedFile.kind].
IconData fileKindIcon(String kind) => switch (kind) {
  'image' => Icons.image_outlined,
  'pdf' => Icons.picture_as_pdf_outlined,
  'document' => Icons.description_outlined,
  'sheet' => Icons.table_chart_outlined,
  'slides' => Icons.slideshow_outlined,
  'archive' => Icons.folder_zip_outlined,
  'media' => Icons.play_circle_outline,
  _ => Icons.insert_drive_file_outlined,
};

/// Shows a file, or downloads what cannot be shown.
void openAttachedFile(
  BuildContext context,
  WidgetRef ref,
  String messageId,
  AttachmentInfo info,
) {
  if (previewKind(info) == null) {
    unawaited(downloadAttachment(context, ref, messageId, info));
    return;
  }
  Navigator.of(context).push(
    MaterialPageRoute<void>(
      fullscreenDialog: true,
      builder: (_) => AttachmentViewer(
        messageId: messageId,
        files: [info],
        start: 0,
        onDownload: (context, file) =>
            downloadAttachment(context, ref, messageId, file),
      ),
    ),
  );
}

/// The start of a file name. The icon tells most kinds; for the others the
/// ending stays: `Quarterl….blend`.
String shortFileName(String name, String kind, {int max = 14}) {
  final all = name.characters;
  if (all.length <= max) return name;
  final dot = name.lastIndexOf('.');
  final end = kind == 'other' && dot > 0 && name.length - dot <= 6
      ? name.substring(dot)
      : '';
  return '${all.take(max - 1 - end.length).toString().trimRight()}…$end';
}

/// The first files of a conversation as small pills, and how many more there
/// are.
class FilePills extends ConsumerWidget {
  const FilePills({super.key, required this.thread, required this.canOpen});
  final ThreadSummary thread;

  /// Otherwise a tap does what it does on the rest of the row.
  final bool canOpen;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final t = Theme.of(context);
    final cs = t.colorScheme;
    final style = t.textTheme.labelMedium?.copyWith(color: cs.onSurfaceVariant);
    final more = thread.fileCount - thread.files.length;
    Widget pill(int i, ThreadFile f) {
      final name = fileName(l, f.info);
      return Tooltip(
        message: name,
        child: Material(
          key: Key('file.${thread.id}.$i'),
          type: MaterialType.transparency,
          shape: StadiumBorder(side: BorderSide(color: cs.outlineVariant)),
          clipBehavior: Clip.antiAlias,
          child: InkWell(
            onTap: canOpen
                ? () => openAttachedFile(context, ref, f.messageId, f.info)
                : null,
            child: Padding(
              padding: const EdgeInsets.fromLTRB(8, 5, 10, 5),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Icon(fileKindIcon(f.kind), size: 16, color: cs.primary),
                  const SizedBox(width: 4),
                  Flexible(
                    child: Text(
                      shortFileName(name, f.kind),
                      maxLines: 1,
                      softWrap: false,
                      overflow: TextOverflow.ellipsis,
                      style: style,
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      );
    }

    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        for (final (i, f) in thread.files.indexed) ...[
          if (i > 0) const SizedBox(width: 6),
          Flexible(child: pill(i, f)),
        ],
        if (more > 0) ...[
          const SizedBox(width: 6),
          Text(
            '+$more',
            key: Key('files.more.${thread.id}'),
            semanticsLabel: l.moreFiles(more),
            style: style,
          ),
        ],
      ],
    );
  }
}
