import 'dart:async';
import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/files/file_saver.dart' show safeFilename;
import '../../core/outside/outside_request.dart';
import '../../core/toast/toast.dart';
import '../../features/compose/format_default.dart';
import '../../l10n/l10n.dart';
import 'body_editor.dart' show PickedFile;
import 'compose_draft.dart';
import 'compose_screen.dart';
import 'outgoing.dart';

/// Opens the composer for what other apps bring: a tapped email address or
/// something shared.
class OutsideRequestHost extends ConsumerStatefulWidget {
  const OutsideRequestHost({super.key, required this.child});
  final Widget child;

  @override
  ConsumerState<OutsideRequestHost> createState() => _OutsideRequestHostState();
}

class _OutsideRequestHostState extends ConsumerState<OutsideRequestHost> {
  late final OutsideRequests? _outside = ref.read(outsideRequestsProvider);
  AppLifecycleListener? _resumed;

  /// Taken while this was being replaced, for the next one.
  static OutsideRequest? _held;

  @override
  void initState() {
    super.initState();
    final outside = _outside;
    if (outside == null) return;
    _resumed = AppLifecycleListener(onResume: _take);
    outside.listen(_take);
    WidgetsBinding.instance.addPostFrameCallback((_) => _take());
  }

  @override
  void dispose() {
    _resumed?.dispose();
    super.dispose();
  }

  Future<void> _take() async {
    OutsideRequest? r = _held;
    _held = null;
    try {
      r ??= await _outside!.take();
    } catch (e) {
      debugPrint('outside request: $e');
    }
    if (r == null) return;
    if (!mounted) {
      _held = r;
      return;
    }
    final l = context.l10n;
    final files = <PickedFile>[];
    for (final f in r.files) {
      final name = safeFilename(f.name);
      final bytes = f.bytes;
      if (bytes == null) {
        context.toasts.error(l.sharedFileUnreadable(name));
      } else {
        files.add(PickedFile(name, bytes, f.type));
      }
    }
    final format = ref.read(defaultBodyFormatProvider);
    unawaited(
      openComposer(
        context,
        ComposeDraft(
          to: r.to,
          cc: r.cc,
          bcc: r.bcc,
          subject: r.subject,
          // Text, whoever wrote it: never markup.
          body: format == BodyFormat.html && r.text.isNotEmpty
              ? '<p>${const HtmlEscape(HtmlEscapeMode.element).convert(r.text).replaceAll('\n', '<br>\n')}</p>'
              : r.text,
          format: format,
          files: files,
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) => widget.child;
}
