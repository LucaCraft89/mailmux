import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/push/device_push.dart';
import '../shell/home_shell.dart' show kMediumWidth;
import 'mail_controllers.dart';
import 'thread_view.dart';

/// Shows the conversation whose notification was tapped, on top of whatever
/// is open.
class NoticeOpener extends ConsumerStatefulWidget {
  const NoticeOpener({super.key, required this.child});
  final Widget child;

  @override
  ConsumerState<NoticeOpener> createState() => _NoticeOpenerState();
}

class _NoticeOpenerState extends ConsumerState<NoticeOpener> {
  @override
  void initState() {
    super.initState();
    openedNotice.addListener(_later);
    _later();
  }

  @override
  void dispose() {
    openedNotice.removeListener(_later);
    super.dispose();
  }

  void _later() {
    if (openedNotice.value == null) return;
    WidgetsBinding.instance
      ..addPostFrameCallback((_) => _open())
      ..ensureVisualUpdate();
  }

  void _open() {
    final o = openedNotice.value;
    if (!mounted || o == null) return;
    openedNotice.value = null;
    final wide = MediaQuery.sizeOf(context).width >= kMediumWidth;
    if (wide && (ModalRoute.of(context)?.isCurrent ?? true)) {
      ref.read(selectedThreadProvider.notifier).select(o.threadId);
    } else {
      Navigator.of(context).push(
        MaterialPageRoute<void>(
          builder: (_) =>
              ThreadScreen(threadId: o.threadId, subject: o.subject),
        ),
      );
    }
  }

  @override
  Widget build(BuildContext context) => widget.child;
}
