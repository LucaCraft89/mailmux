import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/util/dates.dart';
import '../../core/widgets/page_column.dart';
import '../../l10n/l10n.dart';
import '../accounts/account_scope.dart';
import '../auth/session_controller.dart';
import '../theme/theme_settings.dart' show Corners;
import 'attachment_viewer.dart';
import 'attachments.dart';
import 'thread_view.dart';

/// All files of the user's mail, the newest first.
class FilesScreen extends ConsumerStatefulWidget {
  const FilesScreen({super.key});

  @override
  ConsumerState<FilesScreen> createState() => _FilesScreenState();
}

class _FilesScreenState extends ConsumerState<FilesScreen> {
  static const _page = 60;

  final _query = TextEditingController();
  final _scroll = ScrollController();
  Timer? _typing;
  String? _kind;
  List<AttachedFile>? _files;
  Object? _error;
  bool _more = false;
  bool _loading = false;

  /// Answers to an earlier question are dropped.
  int _asked = 0;

  @override
  void initState() {
    super.initState();
    _scroll.addListener(_onScroll);
    unawaited(_load());
  }

  @override
  void dispose() {
    _typing?.cancel();
    _query.dispose();
    _scroll.dispose();
    super.dispose();
  }

  void _onScroll() {
    if (_scroll.position.extentAfter < 600 && _more && !_loading) {
      unawaited(_load(next: true));
    }
  }

  Future<void> _load({bool next = false}) async {
    final asked = ++_asked;
    setState(() {
      _loading = true;
      _error = null;
    });
    final scope = ref.read(accountScopeProvider);
    try {
      final got = await ref
          .read(apiProvider)
          .files(
            q: _query.text.trim(),
            kind: _kind,
            account: scope.accountId,
            group: scope.groupId,
            after: next ? _files?.lastOrNull : null,
            limit: _page,
          );
      if (!mounted || asked != _asked) return;
      if (!next && _scroll.hasClients) _scroll.jumpTo(0);
      setState(() {
        _files = [if (next) ...?_files, ...got];
        _more = got.length == _page;
      });
      // A tall window shows more than one page.
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted && _scroll.hasClients) _onScroll();
      });
    } catch (e) {
      if (!mounted || asked != _asked) return;
      setState(() {
        _error = e;
        _more = false;
        if (!next) _files = null;
      });
    } finally {
      if (mounted && asked == _asked) setState(() => _loading = false);
    }
  }

  void _open(AttachedFile f) {
    if (previewKind(f.info) == null) {
      unawaited(downloadAttachment(context, ref, f.messageId, f.info));
      return;
    }
    Navigator.of(context).push(
      MaterialPageRoute<void>(
        fullscreenDialog: true,
        builder: (_) => AttachmentViewer(
          messageId: f.messageId,
          files: [f.info],
          start: 0,
          onDownload: (context, file) =>
              downloadAttachment(context, ref, f.messageId, file),
        ),
      ),
    );
  }

  void _goTo(AttachedFile f) => Navigator.of(context).push(
    MaterialPageRoute<void>(
      builder: (_) => ThreadScreen(threadId: f.threadId!, subject: f.subject),
    ),
  );

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final files = _files;
    final kinds = {
      null: l.filesAll,
      'image': l.filesImages,
      'pdf': l.filesPdf,
      'document': l.filesDocuments,
      'sheet': l.filesSheets,
      'slides': l.filesSlides,
      'archive': l.filesArchives,
      'media': l.filesMedia,
      'other': l.filesOther,
    };
    final Widget list;
    if (_error != null && files == null) {
      list = _Middle(
        text: _error is NotFoundException
            ? l.featureNotOnServer
            : describeError(l, _error!),
        onRetry: _load,
      );
    } else if (files == null) {
      list = const SliverFillRemaining(
        hasScrollBody: false,
        child: Center(child: LoadingIndicator()),
      );
    } else if (files.isEmpty) {
      list = _Middle(text: l.filesNone);
    } else if (_kind == 'image') {
      list = SliverPadding(
        padding: const EdgeInsets.symmetric(horizontal: 16),
        sliver: SliverGrid.builder(
          gridDelegate: const SliverGridDelegateWithMaxCrossAxisExtent(
            maxCrossAxisExtent: 200,
            mainAxisSpacing: 8,
            crossAxisSpacing: 8,
          ),
          itemCount: files.length,
          itemBuilder: (_, i) => _GridPicture(
            files[i],
            onTap: () => _open(files[i]),
            onLongPress: files[i].threadId == null
                ? null
                : () => _goTo(files[i]),
          ),
        ),
      );
    } else {
      list = SliverList.builder(
        itemCount: files.length,
        itemBuilder: (_, i) => _Row(
          files[i],
          onTap: () => _open(files[i]),
          onDownload: () => downloadAttachment(
            context,
            ref,
            files[i].messageId,
            files[i].info,
          ),
          onGoTo: files[i].threadId == null ? null : () => _goTo(files[i]),
        ),
      );
    }
    return Scaffold(
      appBar: AppBar(title: Text(l.files)),
      body: PageColumn(
        maxWidth: 900,
        child: Column(
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 4, 16, 8),
              child: SearchBar(
                key: const Key('files.search'),
                controller: _query,
                hintText: l.filesSearch,
                constraints: const BoxConstraints(minHeight: 56),
                elevation: const WidgetStatePropertyAll(0),
                leading: const Padding(
                  padding: EdgeInsets.only(left: 8),
                  child: Icon(Icons.search),
                ),
                onChanged: (_) {
                  _typing?.cancel();
                  _typing = Timer(const Duration(milliseconds: 350), _load);
                },
                onSubmitted: (_) {
                  _typing?.cancel();
                  unawaited(_load());
                },
              ),
            ),
            SizedBox(
              height: 48,
              child: ListView(
                scrollDirection: Axis.horizontal,
                padding: const EdgeInsets.symmetric(horizontal: 16),
                children: [
                  for (final k in kinds.entries)
                    Padding(
                      padding: const EdgeInsets.only(right: 8),
                      child: FilterChip(
                        key: Key('files.kind.${k.key ?? 'all'}'),
                        label: Text(k.value),
                        selected: _kind == k.key,
                        onSelected: (_) {
                          _kind = k.key;
                          _files = null;
                          unawaited(_load());
                        },
                      ),
                    ),
                ],
              ),
            ),
            SizedBox(
              height: 8,
              child: _loading && files != null
                  ? const Align(child: LinearProgressIndicator())
                  : null,
            ),
            Expanded(
              child: CustomScrollView(
                controller: _scroll,
                slivers: [
                  list,
                  if (_error != null && files != null)
                    SliverToBoxAdapter(
                      child: Padding(
                        padding: const EdgeInsets.all(16),
                        child: Text(
                          describeError(l, _error!),
                          textAlign: TextAlign.center,
                          style: t.textTheme.bodyMedium,
                        ),
                      ),
                    ),
                  const SliverToBoxAdapter(child: SizedBox(height: 24)),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _Middle extends StatelessWidget {
  const _Middle({required this.text, this.onRetry});
  final String text;
  final VoidCallback? onRetry;

  @override
  Widget build(BuildContext context) => SliverFillRemaining(
    hasScrollBody: false,
    child: Center(
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(text, textAlign: TextAlign.center),
            if (onRetry != null)
              TextButton(onPressed: onRetry, child: Text(context.l10n.retry)),
          ],
        ),
      ),
    ),
  );
}

IconData _icon(String kind) => switch (kind) {
  'image' => Icons.image_outlined,
  'pdf' => Icons.picture_as_pdf_outlined,
  'document' => Icons.description_outlined,
  'sheet' => Icons.table_chart_outlined,
  'slides' => Icons.slideshow_outlined,
  'archive' => Icons.folder_zip_outlined,
  'media' => Icons.play_circle_outline,
  _ => Icons.insert_drive_file_outlined,
};

/// The picture itself where the server makes a small copy, or an icon.
class _Preview extends ConsumerWidget {
  const _Preview(this.file);
  final AttachedFile file;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final cs = Theme.of(context).colorScheme;
    final icon = Icon(_icon(file.kind), color: cs.onSecondaryContainer);
    final bytes = previewKind(file.info) == PreviewKind.image
        ? ref
              .watch(thumbnailProvider((file.messageId, file.info.partIndex)))
              .value
        : null;
    return ColoredBox(
      color: cs.secondaryContainer,
      child: bytes == null
          ? Center(child: icon)
          : Image.memory(
              bytes,
              fit: BoxFit.cover,
              gaplessPlayback: true,
              excludeFromSemantics: true,
              errorBuilder: (_, _, _) => Center(child: icon),
            ),
    );
  }
}

class _Row extends StatelessWidget {
  const _Row(
    this.file, {
    required this.onTap,
    required this.onDownload,
    required this.onGoTo,
  });
  final AttachedFile file;
  final VoidCallback onTap;
  final VoidCallback onDownload;
  final VoidCallback? onGoTo;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final locale = Localizations.localeOf(context).toLanguageTag();
    final subject = file.subject.isEmpty ? l.noSubject : file.subject;
    return ListTile(
      key: Key('file.${file.messageId}.${file.n}'),
      contentPadding: const EdgeInsetsDirectional.only(start: 16, end: 4),
      leading: ClipRRect(
        borderRadius: Corners.of(context, 12),
        child: SizedBox.square(dimension: 48, child: _Preview(file)),
      ),
      title: Text(
        file.info.filename ?? l.attachmentUnnamed,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
      ),
      subtitle: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            '${file.from} · $subject',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
          Text(
            '${formatRelativeDate(file.day, locale: locale)} · '
            '${fileSize(file.info.size)}',
          ),
        ],
      ),
      isThreeLine: true,
      onTap: onTap,
      trailing: PopupMenuButton<VoidCallback>(
        key: Key('file.menu.${file.messageId}.${file.n}'),
        onSelected: (f) => f(),
        itemBuilder: (_) => [
          PopupMenuItem(value: onDownload, child: Text(l.download)),
          if (onGoTo != null)
            PopupMenuItem(value: onGoTo, child: Text(l.filesGoTo)),
        ],
      ),
    );
  }
}

class _GridPicture extends StatelessWidget {
  const _GridPicture(this.file, {required this.onTap, this.onLongPress});
  final AttachedFile file;
  final VoidCallback onTap;
  final VoidCallback? onLongPress;

  @override
  Widget build(BuildContext context) {
    final name = file.info.filename ?? context.l10n.attachmentUnnamed;
    return Tooltip(
      message: '$name\n${file.from}',
      // A long press goes to the conversation.
      triggerMode: TooltipTriggerMode.manual,
      child: Material(
        borderRadius: Corners.of(context, 12),
        clipBehavior: Clip.antiAlias,
        child: Stack(
          fit: StackFit.expand,
          children: [
            _Preview(file),
            Semantics(
              label: name,
              button: true,
              child: Material(
                type: MaterialType.transparency,
                child: InkWell(
                  key: Key('file.${file.messageId}.${file.n}'),
                  onTap: onTap,
                  onLongPress: onLongPress,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
