import 'dart:async';
import 'dart:convert';

import 'package:flutter/services.dart' show MissingPluginException;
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

/// What other apps asked for and nobody has opened yet. Kept here, since the
/// home screen can be replaced while a request is on its way.
class OutsideInbox extends Notifier<List<OutsideRequest>> {
  late final OutsideRequests? _outside = ref.read(outsideRequestsProvider);

  @override
  List<OutsideRequest> build() {
    final outside = _outside;
    if (outside != null) {
      final resumed = AppLifecycleListener(onResume: _take);
      ref.onDispose(resumed.dispose);
      outside.listen(_take);
      Future.microtask(_take);
    }
    return const [];
  }

  Future<void> _take() async {
    try {
      final r = await _outside!.take();
      if (r != null && ref.mounted) state = [...state, r];
    } on MissingPluginException {
      // In tests.
    } catch (e) {
      debugPrint('outside request: $e');
    }
  }

  List<OutsideRequest> open() {
    final all = state;
    if (all.isNotEmpty) state = const [];
    return all;
  }
}

final outsideInboxProvider =
    NotifierProvider<OutsideInbox, List<OutsideRequest>>(OutsideInbox.new);

/// Opens the composer for what other apps bring: a tapped email address or
/// something shared.
class OutsideRequestHost extends ConsumerStatefulWidget {
  const OutsideRequestHost({super.key, required this.child});
  final Widget child;

  @override
  ConsumerState<OutsideRequestHost> createState() => _OutsideRequestHostState();
}

class _OutsideRequestHostState extends ConsumerState<OutsideRequestHost> {
  @override
  void initState() {
    super.initState();
    ref.listenManual(outsideInboxProvider, (_, all) {
      if (all.isEmpty) return;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        ref.read(outsideInboxProvider.notifier).open().forEach(_open);
      });
      WidgetsBinding.instance.scheduleFrame();
    }, fireImmediately: true);
  }

  void _open(OutsideRequest r) {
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
