import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pdfrx/pdfrx.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../l10n/l10n.dart';
import 'attached_mail.dart';
import 'attachments.dart' show fileName;
import '../auth/session_controller.dart';
import '../../core/widgets/loading.dart';
import '../theme/theme_settings.dart';

enum PreviewKind { image, pdf, text, office, mail }

/// How [a] can be shown, null if only by another program. By file name
/// first: many senders label everything octet-stream. The server reads text
/// out of the same kinds (`Kind::of` in extract.rs).
PreviewKind? previewKind(AttachmentInfo a) {
  final name = a.filename?.toLowerCase() ?? '';
  final dot = name.lastIndexOf('.');
  switch (dot < 0 ? '' : name.substring(dot + 1).trim()) {
    case 'png' || 'jpg' || 'jpeg' || 'gif' || 'webp' || 'bmp':
      return PreviewKind.image;
    case 'pdf':
      return PreviewKind.pdf;
    case 'txt' || 'csv' || 'tsv' || 'md' || 'log':
      return PreviewKind.text;
    case 'docx' || 'docm' || 'xlsx' || 'xlsm' || 'pptx' || 'pptm':
    case 'odt' || 'ods' || 'odp':
    case 'doc' || 'dot' || 'xls' || 'xlt' || 'ppt' || 'pps' || 'pot':
      return PreviewKind.office;
    case 'eml':
      return PreviewKind.mail;
  }
  return switch (a.contentType.toLowerCase()) {
    'image/png' ||
    'image/jpeg' ||
    'image/jpg' ||
    'image/gif' ||
    'image/webp' ||
    'image/bmp' => PreviewKind.image,
    'application/pdf' => PreviewKind.pdf,
    'message/rfc822' => PreviewKind.mail,
    _ => null,
  };
}

typedef _Part = (String message, int part);

final _bytesProvider = FutureProvider.autoDispose.family<Uint8List, _Part>(
  (ref, p) => ref.watch(apiProvider).attachment(p.$1, p.$2),
);

final _textProvider = FutureProvider.autoDispose
    .family<({String? text, bool cut}), _Part>(
      (ref, p) => ref.watch(apiProvider).attachmentText(p.$1, p.$2),
    );

/// Shows a message's files inside the app, one at a time.
class AttachmentViewer extends ConsumerStatefulWidget {
  const AttachmentViewer({
    super.key,
    required this.messageId,
    required this.files,
    required this.start,
    required this.onDownload,
  });

  final String messageId;

  /// Those with a [previewKind].
  final List<AttachmentInfo> files;
  final int start;
  final void Function(BuildContext context, AttachmentInfo file) onDownload;

  @override
  ConsumerState<AttachmentViewer> createState() => _AttachmentViewerState();
}

class _AttachmentViewerState extends ConsumerState<AttachmentViewer> {
  late int _at = widget.start;

  void _go(int by) {
    final to = _at + by;
    if (to >= 0 && to < widget.files.length) setState(() => _at = to);
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final file = widget.files[_at];
    final several = widget.files.length > 1;
    return CallbackShortcuts(
      bindings: {
        const SingleActivator(LogicalKeyboardKey.escape): () =>
            Navigator.of(context).maybePop(),
        const SingleActivator(LogicalKeyboardKey.arrowLeft): () => _go(-1),
        const SingleActivator(LogicalKeyboardKey.arrowRight): () => _go(1),
      },
      child: Focus(
        autofocus: true,
        child: Scaffold(
          key: const Key('attachment.viewer'),
          appBar: AppBar(
            title: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  fileName(l, file),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: t.textTheme.titleMedium,
                ),
                if (several)
                  Text(
                    l.attachmentCount(_at + 1, widget.files.length),
                    style: t.textTheme.bodySmall,
                  ),
              ],
            ),
            actions: [
              if (several) ...[
                IconButton(
                  key: const Key('attachment.previous'),
                  tooltip: l.attachmentPrevious,
                  icon: const Icon(Icons.chevron_left),
                  onPressed: _at == 0 ? null : () => _go(-1),
                ),
                IconButton(
                  key: const Key('attachment.next'),
                  tooltip: l.attachmentNext,
                  icon: const Icon(Icons.chevron_right),
                  onPressed: _at == widget.files.length - 1
                      ? null
                      : () => _go(1),
                ),
              ],
              IconButton(
                key: const Key('attachment.download'),
                tooltip: l.download,
                icon: const Icon(Icons.download),
                onPressed: () => widget.onDownload(context, file),
              ),
            ],
          ),
          body: KeyedSubtree(
            key: ValueKey(file.partIndex),
            child: switch (previewKind(file)) {
              PreviewKind.image => _bytes(file, (b) => _Picture(b)),
              PreviewKind.pdf => _bytes(
                file,
                (b) => _Pdf('${widget.messageId}/${file.partIndex}', b),
              ),
              PreviewKind.text => _text(file, office: false),
              PreviewKind.office => _text(file, office: true),
              PreviewKind.mail => AttachedMailView(
                id: '${widget.messageId}.${file.partIndex}',
              ),
              null => _Problem(l.attachmentUnreadable),
            },
          ),
        ),
      ),
    );
  }

  Widget _load<T>(AsyncValue<T> v, Widget Function(T) show) {
    final l = context.l10n;
    return v.when(
      loading: () => const Loading(),
      error: (e, _) => _Problem(
        e is ConflictException ? l.virusFound : describeError(l, e),
        virus: e is ConflictException,
      ),
      data: show,
    );
  }

  Widget _bytes(AttachmentInfo a, Widget Function(Uint8List) show) =>
      _load(ref.watch(_bytesProvider((widget.messageId, a.partIndex))), show);

  Widget _text(AttachmentInfo a, {required bool office}) =>
      _load(ref.watch(_textProvider((widget.messageId, a.partIndex))), (r) {
        final l = context.l10n;
        final t = Theme.of(context);
        final text = r.text;
        if (text == null) return _Problem(l.attachmentNoText);
        return SelectionArea(
          child: ListView(
            padding: const EdgeInsets.all(16),
            children: [
              for (final note in [
                if (office) l.attachmentTextOnly,
                if (r.cut) l.attachmentTextCut,
              ])
                Padding(
                  padding: const EdgeInsets.only(bottom: 12),
                  child: Text(
                    note,
                    style: t.textTheme.bodySmall?.copyWith(
                      color: t.colorScheme.onSurfaceVariant,
                    ),
                  ),
                ),
              // In parts, so that a long text is laid out only where seen.
              for (final part in _parts(text))
                Text(
                  part,
                  style: office
                      ? t.textTheme.bodyMedium
                      : t.textTheme.bodyMedium?.merge(CodeFont.of(context)),
                ),
            ],
          ),
        );
      });

  static Iterable<String> _parts(String text) sync* {
    final lines = text.split('\n');
    for (var i = 0; i < lines.length; i += 40) {
      yield lines.skip(i).take(40).join('\n');
    }
  }
}

class _Problem extends StatelessWidget {
  const _Problem(this.text, {this.virus = false});
  final String text;
  final bool virus;

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(32),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(
              virus ? Icons.bug_report_outlined : Icons.visibility_off_outlined,
              size: 40,
              color: virus ? cs.error : cs.onSurfaceVariant,
            ),
            const SizedBox(height: 12),
            Text(text, textAlign: TextAlign.center),
          ],
        ),
      ),
    );
  }
}

class _Picture extends StatelessWidget {
  const _Picture(this.bytes);
  final Uint8List bytes;

  @override
  Widget build(BuildContext context) => InteractiveViewer(
    maxScale: 8,
    child: SizedBox.expand(
      child: Image(
        // Not larger than needed: a small file can hold a giant picture.
        image: ResizeImage(
          MemoryImage(bytes),
          width: 4096,
          height: 4096,
          policy: ResizeImagePolicy.fit,
        ),
        fit: BoxFit.scaleDown,
        errorBuilder: (context, _, _) =>
            _Problem(context.l10n.attachmentUnreadable),
      ),
    ),
  );
}

class _Pdf extends StatefulWidget {
  const _Pdf(this.name, this.bytes);

  /// Tells documents apart in the renderer's cache.
  final String name;
  final Uint8List bytes;

  @override
  State<_Pdf> createState() => _PdfState();
}

class _PdfState extends State<_Pdf> {
  final _controller = PdfViewerController();

  Future<String?> _password() async {
    if (!mounted) return null;
    return showDialog<String>(
      context: context,
      builder: (_) => const _PasswordDialog(),
    );
  }

  Future<void> _link(PdfLink link) async {
    if (link.dest case final dest?) {
      await _controller.goToDest(dest);
      return;
    }
    final url = link.url;
    if (url == null ||
        !const {'http', 'https', 'mailto'}.contains(url.scheme)) {
      return;
    }
    final open = await showDialog<bool>(
      context: context,
      builder: (context) {
        final l = context.l10n;
        return AlertDialog(
          title: Text(url.scheme == 'mailto' ? url.path : url.host),
          content: Text('$url\n\n${l.attachmentLinkAsk}'),
          actions: [
            TextButton(
              onPressed: () => Navigator.of(context).pop(false),
              child: Text(l.cancel),
            ),
            FilledButton(
              onPressed: () => Navigator.of(context).pop(true),
              child: Text(l.attachmentOpen),
            ),
          ],
        );
      },
    );
    if (open == true) {
      await launchUrl(url, mode: LaunchMode.externalApplication);
    }
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    return PdfViewer.data(
      widget.bytes,
      sourceName: widget.name,
      controller: _controller,
      passwordProvider: _password,
      params: PdfViewerParams(
        backgroundColor: cs.surfaceContainerHighest,
        loadingBannerBuilder: (_, _, _) => const Loading(),
        errorBannerBuilder: (context, _, _, _) =>
            _Problem(context.l10n.attachmentUnreadable),
        linkHandlerParams: PdfLinkHandlerParams(
          onLinkTap: _link,
          // Only what the file marks as a link.
          enableAutoLinkDetection: false,
        ),
      ),
    );
  }
}

class _PasswordDialog extends StatefulWidget {
  const _PasswordDialog();

  @override
  State<_PasswordDialog> createState() => _PasswordDialogState();
}

class _PasswordDialogState extends State<_PasswordDialog> {
  final _text = TextEditingController();

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  void _done() => Navigator.of(context).pop(_text.text);

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    return AlertDialog(
      scrollable: true,
      title: Text(l.attachmentPassword),
      content: TextField(
        key: const Key('attachment.password'),
        controller: _text,
        autofocus: true,
        obscureText: true,
        autocorrect: false,
        enableSuggestions: false,
        decoration: InputDecoration(labelText: l.password),
        onSubmitted: (_) => _done(),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: Text(l.cancel),
        ),
        FilledButton(onPressed: _done, child: Text(l.attachmentOpen)),
      ],
    );
  }
}
