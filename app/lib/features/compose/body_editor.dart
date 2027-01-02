import 'dart:async';
import 'dart:math' as math;

import 'package:file_picker/file_picker.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../core/motion/motion.dart';
import '../../l10n/l10n.dart';
import '../mail/html_view.dart';
import 'file_intake.dart';
import 'outgoing.dart';
import '../theme/theme_settings.dart';
import '../../core/widgets/loading.dart';

// ---- File picking (overridable in tests) ----

class PickedFile {
  const PickedFile(this.name, this.bytes, this.contentType);
  final String name;
  final Uint8List bytes;
  final String contentType;
}

typedef FilePickFn = Future<List<PickedFile>> Function({required bool images});

final filePickerProvider = Provider<FilePickFn>((ref) => _pickWithPlugin);

Future<List<PickedFile>> _pickWithPlugin({required bool images}) async {
  final files = await FilePicker.pickFiles(
    type: images ? FileType.image : FileType.any,
  );
  return [
    for (final f in files)
      PickedFile(
        f.name,
        await f.xFile.readAsBytes(),
        f.xFile.mimeType ?? guessContentType(f.name),
      ),
  ];
}

String guessContentType(String name) {
  final ext = name.contains('.') ? name.split('.').last.toLowerCase() : '';
  return switch (ext) {
    'png' => 'image/png',
    'jpg' || 'jpeg' => 'image/jpeg',
    'gif' => 'image/gif',
    'webp' => 'image/webp',
    'svg' => 'image/svg+xml',
    'heic' => 'image/heic',
    'pdf' => 'application/pdf',
    'txt' => 'text/plain',
    'csv' => 'text/csv',
    'zip' => 'application/zip',
    'doc' => 'application/msword',
    'docx' =>
      'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
    'xlsx' =>
      'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
    'pptx' => 'application/vnd.openxmlformats-officedocument.presentationml.presentation',
    _ => 'application/octet-stream',
  };
}

String formatSize(int bytes) {
  if (bytes < 1024) return '$bytes B';
  if (bytes < 1024 * 1024) return '${(bytes / 1024).toStringAsFixed(0)} KB';
  if (bytes < 1 << 30) return '${(bytes / (1 << 20)).toStringAsFixed(1)} MB';
  return '${(bytes / (1 << 30)).toStringAsFixed(1)} GB';
}

// ---- Text editing commands ----

/// Formatting edits on a plain [TextEditingController], for Markdown or HTML
/// source. Each keeps a sensible selection so commands can be chained.
class EditCommands {
  EditCommands(this.c, this.format);
  final TextEditingController c;
  final BodyFormat format;

  TextSelection get _sel {
    final s = c.selection;
    if (s.isValid) return s;
    return TextSelection.collapsed(offset: c.text.length);
  }

  void _replace(int start, int end, String text, TextSelection selection) {
    c.value = TextEditingValue(
      text: c.text.replaceRange(start, end, text),
      selection: selection,
    );
  }

  /// Wraps the selection (or a placeholder) in [left] and [right]; unwraps
  /// it when it is already wrapped.
  void wrap(String left, String right, String placeholder) {
    final s = _sel;
    final text = c.text;
    final inner = s.textInside(text);
    final before = text.substring(0, s.start);
    final after = text.substring(s.end);
    if (inner.isNotEmpty && before.endsWith(left) && after.startsWith(right)) {
      _replace(
        s.start - left.length,
        s.end + right.length,
        inner,
        TextSelection(
          baseOffset: s.start - left.length,
          extentOffset: s.end - left.length,
        ),
      );
      return;
    }
    final body = inner.isEmpty ? placeholder : inner;
    _replace(
      s.start,
      s.end,
      '$left$body$right',
      TextSelection(
        baseOffset: s.start + left.length,
        extentOffset: s.start + left.length + body.length,
      ),
    );
  }

  /// Adds [prefix] to every selected line (or removes it from all of them).
  /// `numbered` uses 1., 2., …
  void prefixLines(String prefix, {bool numbered = false}) {
    final s = _sel;
    final text = c.text;
    final start = _lineStart(text, s.start);
    var end = text.indexOf('\n', s.end);
    if (end < 0) end = text.length;
    final lines = text.substring(start, end).split('\n');
    final numberRe = RegExp(r'^\d+\. ');
    final all = lines.every(
      (l) => numbered ? numberRe.hasMatch(l) : l.startsWith(prefix),
    );
    final out = <String>[
      for (var i = 0; i < lines.length; i++)
        all
            ? lines[i].replaceFirst(numbered ? numberRe : prefix, '')
            : '${numbered ? '${i + 1}. ' : prefix}${lines[i]}',
    ].join('\n');
    _replace(
      start,
      end,
      out,
      // The cursor stays where it was: a selected marker would go with the
      // next letter typed.
      s.isCollapsed
          ? TextSelection.collapsed(
              offset: math.max(start, s.start + out.length - (end - start)),
            )
          : TextSelection(baseOffset: start, extentOffset: start + out.length),
    );
  }

  /// Inserts [block] on lines of its own at the cursor.
  void insertBlock(String block, {int? caretInBlock}) {
    final s = _sel;
    final text = c.text;
    final before = text.substring(0, s.start);
    final pre = before.isEmpty || before.endsWith('\n') ? '' : '\n';
    final after = text.substring(s.end);
    final post = after.startsWith('\n') ? '' : '\n';
    final insert = '$pre$block$post';
    final caret = s.start + pre.length + (caretInBlock ?? block.length);
    _replace(s.start, s.end, insert, TextSelection.collapsed(offset: caret));
  }

  void insertInline(String snippet) {
    final s = _sel;
    _replace(
      s.start,
      s.end,
      snippet,
      TextSelection.collapsed(offset: s.start + snippet.length),
    );
  }

  bool get _md => format == BodyFormat.markdown;

  void bold() => _md ? wrap('**', '**', 'bold') : wrap('<b>', '</b>', 'bold');
  void italic() =>
      _md ? wrap('_', '_', 'italic') : wrap('<i>', '</i>', 'italic');
  void strike() => _md ? wrap('~~', '~~', 'text') : wrap('<s>', '</s>', 'text');
  void code() =>
      _md ? wrap('`', '`', 'code') : wrap('<code>', '</code>', 'code');
  void codeBlock() {
    final inner = _sel.textInside(c.text);
    if (_md) {
      insertBlock('```\n$inner\n```', caretInBlock: 4 + inner.length);
    } else {
      insertBlock(
        '<pre><code>$inner</code></pre>',
        caretInBlock: 11 + inner.length,
      );
    }
  }

  void bullets() => _md ? prefixLines('- ') : _htmlList('ul');
  void numbers() => _md ? prefixLines('', numbered: true) : _htmlList('ol');
  void quote() =>
      _md ? prefixLines('> ') : wrap('<blockquote>', '</blockquote>', 'quote');
  void heading() => _md ? prefixLines('## ') : wrap('<h2>', '</h2>', 'Heading');

  void _htmlList(String tag) {
    final lines = _sel.textInside(c.text).split('\n');
    final items = lines.map((l) => '  <li>${l.isEmpty ? 'item' : l}</li>');
    insertBlock('<$tag>\n${items.join('\n')}\n</$tag>');
  }

  void link(String label, String url) => insertInline(
    _md ? '[$label]($url)' : '<a href="${_attr(url)}">$label</a>',
  );

  void image(String alt, String uploadId) => insertInline(
    _md
        ? '![${alt.replaceAll(']', '')}](${uploadRef(uploadId)})'
        : '<img src="${uploadRef(uploadId)}" alt="${_attr(alt)}">',
  );

  static String _attr(String s) =>
      s.replaceAll('&', '&amp;').replaceAll('"', '&quot;');
}

int _lineStart(String text, int at) =>
    at == 0 ? 0 : text.lastIndexOf('\n', at - 1) + 1;

/// Enter in a Markdown list or quote starts the next item; in an empty item
/// it ends the list.
class ContinueList extends TextInputFormatter {
  static final _item = RegExp(r'^(\s*)(?:([-*+>])|(\d{1,8})\.) (.*)$');

  @override
  TextEditingValue formatEditUpdate(
    TextEditingValue oldValue,
    TextEditingValue newValue,
  ) {
    final text = newValue.text;
    final at = newValue.selection.start - 1;
    if (!newValue.selection.isCollapsed ||
        at < 0 ||
        text[at] != '\n' ||
        text.length != oldValue.text.length + 1 ||
        text.replaceRange(at, at + 1, '') != oldValue.text) {
      return newValue;
    }
    final start = _lineStart(text, at);
    final m = _item.firstMatch(text.substring(start, at));
    if (m == null) return newValue;
    final (from, to, put) = m[4]!.trim().isEmpty
        ? (start, at + 1, '')
        : (at + 1, at + 1, '${m[1]}${m[2] ?? '${int.parse(m[3]!) + 1}.'} ');
    return TextEditingValue(
      text: text.replaceRange(from, to, put),
      selection: TextSelection.collapsed(offset: from + put.length),
    );
  }
}

// ---- The editor ----

/// The message body: a formatting toolbar, Markdown / HTML / plain source,
/// a rendered preview, and the files that go with it.
class BodyEditor extends StatefulWidget {
  const BodyEditor({
    super.key,
    required this.controller,
    required this.format,
    required this.onFormat,
    required this.attachments,
    required this.onAddFiles,
    required this.onRemove,
    required this.loadBytes,
    this.onFilesArrived,
    this.uploading = 0,
    this.hint,
    this.minLines = 12,
    this.onTap,
  });

  final VoidCallback? onTap;

  /// Files pasted or dropped onto the page, or images a keyboard inserts.
  final ValueChanged<List<PickedFile>>? onFilesArrived;

  final TextEditingController controller;
  final BodyFormat format;
  final ValueChanged<BodyFormat> onFormat;
  final List<Attachment> attachments;

  /// Pick and upload files; `images` to insert them into the body.
  final Future<void> Function({required bool images}) onAddFiles;
  final ValueChanged<Attachment> onRemove;

  /// Bytes of an upload, for previews (cached by the composer).
  final Future<Uint8List?> Function(String uploadId) loadBytes;
  final int uploading;
  final String? hint;
  final int minLines;

  @override
  State<BodyEditor> createState() => _BodyEditorState();
}

class _BodyEditorState extends State<BodyEditor> implements FileIntakeTarget {
  bool _preview = false;
  bool _dragging = false;
  final _focus = FocusNode();

  EditCommands get _cmd => EditCommands(widget.controller, widget.format);

  @override
  void initState() {
    super.initState();
    // The newest composer takes pasted and dropped files until another
    // one's body is focused.
    if (widget.onFilesArrived != null) FileIntake.instance.activate(this);
    _focus.addListener(() {
      if (_focus.hasFocus && widget.onFilesArrived != null) {
        FileIntake.instance.activate(this);
      }
    });
  }

  @override
  void onFilesArrived(List<PickedFile> files) =>
      widget.onFilesArrived?.call(files);

  @override
  void onDragging(bool dragging) {
    if (mounted) setState(() => _dragging = dragging);
  }

  void _inserted(KeyboardInsertedContent c) {
    final data = c.data;
    if (data == null) return;
    final ext = c.mimeType.split('/').last;
    final last = Uri.tryParse(c.uri)?.pathSegments.lastOrNull ?? 'image';
    final name = last.contains('.') ? last : '$last.$ext';
    widget.onFilesArrived?.call([PickedFile(name, data, c.mimeType)]);
  }

  @override
  void dispose() {
    FileIntake.instance.remove(this);
    _focus.dispose();
    super.dispose();
  }

  void _run(void Function(EditCommands) f) {
    if (_preview) setState(() => _preview = false);
    f(_cmd);
    _focus.requestFocus();
  }

  Future<void> _link() async {
    final l = context.l10n;
    final sel = widget.controller.selection;
    final selected = sel.isValid ? sel.textInside(widget.controller.text) : '';
    final label = TextEditingController(text: selected);
    final url = TextEditingController(text: 'https://');
    final ok = await showDialog<bool>(
      context: context,
      builder: (c) => AlertDialog(
        scrollable: true,
        title: Text(l.insertLink),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            TextField(
              key: const Key('link.text'),
              controller: label,
              decoration: InputDecoration(labelText: l.linkText),
            ),
            const SizedBox(height: 12),
            TextField(
              key: const Key('link.url'),
              controller: url,
              autofocus: true,
              keyboardType: TextInputType.url,
              decoration: InputDecoration(labelText: l.linkUrl),
              onSubmitted: (_) => Navigator.pop(c, true),
            ),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(c, false),
            child: Text(l.cancel),
          ),
          FilledButton(
            key: const Key('link.insert'),
            onPressed: () => Navigator.pop(c, true),
            child: Text(l.insert),
          ),
        ],
      ),
    );
    final u = url.text.trim();
    if (ok == true && u.isNotEmpty && u != 'https://') {
      // The dialog took focus; put the selection back before inserting.
      widget.controller.selection = sel;
      _run((c) => c.link(label.text.isEmpty ? u : label.text, u));
    }
  }

  void _setFormat(BodyFormat f) {
    if (f == widget.format) return;
    final c = widget.controller;
    // Carry the content over: Markdown renders to HTML; HTML flattens to text.
    if (widget.format == BodyFormat.markdown && f == BodyFormat.html) {
      c.text = markdownToHtml(c.text);
    } else if (widget.format == BodyFormat.html) {
      c.text = htmlToText(c.text);
    }
    if (f == BodyFormat.plain) _preview = false;
    widget.onFormat(f);
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final rich = widget.format != BodyFormat.plain;

    Widget tool(String key, IconData icon, String tip, VoidCallback onTap) =>
        MotionIconButton(
          key: Key('fmt.$key'),
          icon: icon,
          tooltip: tip,
          onPressed: onTap,
        );

    final toolbar = Material(
      color: cs.surfaceContainerHigh,
      borderRadius: Corners.of(context, 16),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 2),
        child: Wrap(
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            PopupMenuButton<BodyFormat>(
              key: const Key('fmt.format'),
              tooltip: l.bodyFormat,
              initialValue: widget.format,
              onSelected: _setFormat,
              itemBuilder: (_) => [
                for (final f in BodyFormat.values)
                  PopupMenuItem(
                    key: Key('fmt.format.${f.name}'),
                    value: f,
                    child: Text(formatName(l, f)),
                  ),
              ],
              child: Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: 12,
                  vertical: 10,
                ),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Text(
                      formatName(l, widget.format),
                      style: Theme.of(context).textTheme.labelLarge,
                    ),
                    const Icon(Icons.arrow_drop_down, size: 20),
                  ],
                ),
              ),
            ),
            if (rich) ...[
              const _ToolbarDivider(),
              tool(
                'bold',
                Icons.format_bold,
                l.fmtBold,
                () => _run((c) => c.bold()),
              ),
              tool(
                'italic',
                Icons.format_italic,
                l.fmtItalic,
                () => _run((c) => c.italic()),
              ),
              tool(
                'strike',
                Icons.format_strikethrough,
                l.fmtStrike,
                () => _run((c) => c.strike()),
              ),
              tool(
                'heading',
                Icons.title,
                l.fmtHeading,
                () => _run((c) => c.heading()),
              ),
              const _ToolbarDivider(),
              tool('code', Icons.code, l.fmtCode, () => _run((c) => c.code())),
              tool(
                'codeBlock',
                Icons.data_object,
                l.fmtCodeBlock,
                () => _run((c) => c.codeBlock()),
              ),
              tool('link', Icons.link, l.fmtLink, _link),
              tool(
                'quote',
                Icons.format_quote,
                l.fmtQuote,
                () => _run((c) => c.quote()),
              ),
              tool(
                'bullets',
                Icons.format_list_bulleted,
                l.fmtBullets,
                () => _run((c) => c.bullets()),
              ),
              tool(
                'numbers',
                Icons.format_list_numbered,
                l.fmtNumbers,
                () => _run((c) => c.numbers()),
              ),
              const _ToolbarDivider(),
              tool(
                'image',
                Icons.image_outlined,
                l.fmtImage,
                () => widget.onAddFiles(images: true),
              ),
            ] else
              const _ToolbarDivider(),
            tool(
              'attach',
              Icons.attach_file,
              l.attachFiles,
              () => widget.onAddFiles(images: false),
            ),
            if (rich) ...[
              const _ToolbarDivider(),
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: 4),
                child: SegmentedButton<bool>(
                  key: const Key('fmt.mode'),
                  showSelectedIcon: false,
                  style: const ButtonStyle(
                    visualDensity: VisualDensity.compact,
                  ),
                  segments: [
                    ButtonSegment(
                      value: false,
                      label: Text(l.fmtWrite),
                      icon: const Icon(Icons.edit_note, size: 18),
                    ),
                    ButtonSegment(
                      value: true,
                      label: Text(l.fmtPreview),
                      icon: const Icon(Icons.visibility_outlined, size: 18),
                    ),
                  ],
                  selected: {_preview},
                  onSelectionChanged: (s) => setState(() => _preview = s.first),
                ),
              ),
            ],
          ],
        ),
      ),
    );

    final editor = CallbackShortcuts(
      bindings: rich
          ? {
              const SingleActivator(
                LogicalKeyboardKey.keyB,
                control: true,
              ): () =>
                  _run((c) => c.bold()),
              const SingleActivator(
                LogicalKeyboardKey.keyI,
                control: true,
              ): () =>
                  _run((c) => c.italic()),
              const SingleActivator(LogicalKeyboardKey.keyK, control: true):
                  _link,
              const SingleActivator(
                LogicalKeyboardKey.keyE,
                control: true,
              ): () =>
                  _run((c) => c.code()),
            }
          : const {},
      child: TextField(
        key: const Key('compose.body'),
        controller: widget.controller,
        focusNode: _focus,
        inputFormatters: [
          if (widget.format == BodyFormat.markdown) ContinueList(),
        ],
        onTap: widget.onTap,
        contentInsertionConfiguration: widget.onFilesArrived == null
            ? null
            : ContentInsertionConfiguration(
                allowedMimeTypes: const [
                  'image/png',
                  'image/jpeg',
                  'image/gif',
                  'image/webp',
                ],
                onContentInserted: _inserted,
              ),
        minLines: widget.minLines,
        maxLines: null,
        keyboardType: TextInputType.multiline,
        style: widget.format == BodyFormat.plain
            ? null
            : CodeFont.of(context, size: 14, height: 1.4),
        decoration: InputDecoration(
          hintText: widget.hint,
          alignLabelWithHint: true,
        ),
      ),
    );

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        toolbar,
        const SizedBox(height: 8),
        Stack(
          children: [
            FadeThroughBox(
              child: _preview
                  ? _Preview(
                      key: const Key('compose.preview'),
                      source: widget.controller.text,
                      format: widget.format,
                      attachments: widget.attachments,
                      loadBytes: widget.loadBytes,
                      minHeight: widget.minLines * 20.0 + 32,
                    )
                  : KeyedSubtree(key: const ValueKey('write'), child: editor),
            ),
            Positioned.fill(
              child: IgnorePointer(
                child: AnimatedOpacity(
                  key: const Key('compose.dropZone'),
                  opacity: _dragging ? 1 : 0,
                  duration: Durations.short3,
                  child: _DropZone(
                    active: _dragging,
                    label: l.dropFiles,
                    hint: widget.format == BodyFormat.plain
                        ? l.dropFilesHintPlain
                        : l.dropFilesHint,
                  ),
                ),
              ),
            ),
          ],
        ),
        if (widget.attachments.isNotEmpty || widget.uploading > 0) ...[
          const SizedBox(height: 8),
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              for (final a in widget.attachments)
                InputChip(
                  key: Key('attachment.${a.uploadId}'),
                  avatar: Icon(
                    a.isImage
                        ? Icons.image_outlined
                        : Icons.insert_drive_file_outlined,
                    size: 18,
                  ),
                  label: Text('${a.filename} · ${formatSize(a.size)}'),
                  tooltip: a.inline ? l.inlineImage : null,
                  onDeleted: () => widget.onRemove(a),
                  deleteButtonTooltipMessage: l.removeAttachment,
                ),
              if (widget.uploading > 0)
                Chip(
                  key: const Key('attachment.uploading'),
                  avatar: const SizedBox.square(
                    dimension: 16,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  ),
                  label: Text(l.uploading),
                ),
            ],
          ),
        ],
      ],
    );
  }
}

String formatName(AppLocalizations l, BodyFormat f) => switch (f) {
  BodyFormat.markdown => 'Markdown',
  BodyFormat.html => 'HTML',
  BodyFormat.plain => l.plainText,
};

class _ToolbarDivider extends StatelessWidget {
  const _ToolbarDivider();
  @override
  Widget build(BuildContext context) =>
      const SizedBox(height: 24, child: VerticalDivider(width: 12));
}

/// Cross-fades between write and preview without the fade-through scale
/// (the editor is a form field, not a page).
class FadeThroughBox extends StatelessWidget {
  const FadeThroughBox({super.key, required this.child});
  final Widget child;
  @override
  Widget build(BuildContext context) => AnimatedSwitcher(
    duration: reduceMotion(context) ? Duration.zero : Durations.short4,
    child: child,
  );
}

/// Shown over the body while files are dragged over the window: springs in,
/// its dashed outline runs and the icon bobs until the files are dropped.
class _DropZone extends StatefulWidget {
  const _DropZone({
    required this.active,
    required this.label,
    required this.hint,
  });
  final bool active;
  final String label;
  final String hint;

  @override
  State<_DropZone> createState() => _DropZoneState();
}

class _DropZoneState extends State<_DropZone>
    with SingleTickerProviderStateMixin {
  late final AnimationController _loop = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 1400),
  );

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _sync();
  }

  @override
  void didUpdateWidget(_DropZone old) {
    super.didUpdateWidget(old);
    _sync();
  }

  /// The loop runs only while visible.
  void _sync() {
    final run = widget.active && !reduceMotion(context);
    if (run && !_loop.isAnimating) {
      _loop.repeat();
    } else if (!run && _loop.isAnimating) {
      _loop.stop();
    }
  }

  @override
  void dispose() {
    _loop.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    return SpringBuilder(
      target: widget.active ? 1 : 0,
      spring: Springs.expressiveDefaultSpatial,
      builder: (context, t, child) =>
          Transform.scale(scale: 0.94 + 0.06 * t, child: child),
      child: AnimatedBuilder(
        animation: _loop,
        builder: (context, _) => CustomPaint(
          painter: _DashedOutline(
            color: cs.primary,
            fill: cs.primaryContainer.withValues(alpha: 0.92),
            phase: _loop.value,
          ),
          child: Center(
            child: Padding(
              padding: const EdgeInsets.all(16),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Transform.translate(
                    offset: Offset(
                      0,
                      -6 * math.sin(_loop.value * 2 * math.pi).abs(),
                    ),
                    child: Container(
                      width: 56,
                      height: 56,
                      decoration: BoxDecoration(
                        color: cs.primary,
                        shape: BoxShape.circle,
                      ),
                      child: Icon(
                        Icons.file_download_outlined,
                        color: cs.onPrimary,
                        size: 30,
                      ),
                    ),
                  ),
                  const SizedBox(height: 12),
                  Text(
                    widget.label,
                    textAlign: TextAlign.center,
                    style: theme.textTheme.titleMedium?.copyWith(
                      color: cs.onPrimaryContainer,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                  const SizedBox(height: 4),
                  Text(
                    widget.hint,
                    textAlign: TextAlign.center,
                    style: theme.textTheme.bodySmall?.copyWith(
                      color: cs.onPrimaryContainer,
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Rounded box with a dashed outline; [phase] (0 to 1) moves the dashes
/// along by one period.
class _DashedOutline extends CustomPainter {
  _DashedOutline({
    required this.color,
    required this.fill,
    required this.phase,
  });
  final Color color;
  final Color fill;
  final double phase;

  static const _dash = 10.0;
  static const _gap = 7.0;

  @override
  void paint(Canvas canvas, Size size) {
    final r = RRect.fromRectAndRadius(
      Offset.zero & size,
      const Radius.circular(20),
    ).deflate(1.5);
    canvas.drawRRect(r, Paint()..color = fill);
    final stroke = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = 2.5
      ..strokeCap = StrokeCap.round;
    for (final m in (Path()..addRRect(r)).computeMetrics()) {
      var d = -(_dash + _gap) + phase * (_dash + _gap);
      while (d < m.length) {
        final start = math.max(0.0, d);
        final end = math.min(m.length, d + _dash);
        if (end > start) canvas.drawPath(m.extractPath(start, end), stroke);
        d += _dash + _gap;
      }
    }
  }

  @override
  bool shouldRepaint(_DashedOutline old) =>
      old.phase != phase || old.color != color || old.fill != fill;
}

class _Preview extends StatefulWidget {
  const _Preview({
    super.key,
    required this.source,
    required this.format,
    required this.attachments,
    required this.loadBytes,
    required this.minHeight,
  });
  final String source;
  final BodyFormat format;
  final List<Attachment> attachments;
  final Future<Uint8List?> Function(String) loadBytes;
  final double minHeight;

  @override
  State<_Preview> createState() => _PreviewState();
}

class _PreviewState extends State<_Preview> {
  late Future<String> _html = _render();

  Future<String> _render() async {
    final ids = referencedUploads(widget.source);
    final bytes = <String, Uint8List>{};
    for (final id in ids) {
      final b = await widget.loadBytes(id);
      if (b != null) bytes[id] = b;
    }
    final types = {
      for (final a in widget.attachments) a.uploadId: a.contentType,
    };
    return previewHtml(widget.source, widget.format, bytes, types);
  }

  @override
  void didUpdateWidget(_Preview old) {
    super.didUpdateWidget(old);
    if (old.source != widget.source || old.format != widget.format) {
      _html = _render();
    }
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    return Container(
      constraints: BoxConstraints(minHeight: widget.minHeight),
      padding: const EdgeInsets.all(8),
      decoration: BoxDecoration(
        border: Border.all(color: cs.outline),
        borderRadius: BorderRadius.circular(4),
      ),
      child: FutureBuilder(
        future: _html,
        builder: (context, snap) => snap.hasData
            ? MailHtmlView(
                html: snap.data!,
                text: htmlToText(snap.data!),
                // As mail looks once opened.
                themed: true,
              )
            : const Loading(),
      ),
    );
  }
}
