import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/push/device_push.dart';
import '../accounts/account_scope.dart';
import '../compose/compose_screen.dart' show ComposeScreen;
import '../shell/home_shell.dart' show kMediumWidth;
import 'mail_controllers.dart';
import 'mail_view.dart';
import 'thread_view.dart';

/// Shows the conversation whose notification was tapped, on top of whatever
/// is open, or for a stack of them the inbox.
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
    final thread = o.threadId;
    if (thread == null) return _inbox(o.account);
    final wide = MediaQuery.sizeOf(context).width >= kMediumWidth;
    if (wide && (ModalRoute.of(context)?.isCurrent ?? true)) {
      ref.read(selectedThreadProvider.notifier).select(thread);
    } else {
      Navigator.of(context).push(
        MaterialPageRoute<void>(
          builder: (_) => ThreadScreen(threadId: thread, subject: o.subject),
        ),
      );
    }
  }

  void _inbox(String? account) {
    // A message being written stays open.
    Navigator.of(context)
        .popUntil((r) => r.isFirst || r.settings.name == ComposeScreen.route);
    final scope = ref.read(accountScopeProvider);
    if (account != null &&
        !scope.isAll &&
        scope != AccountScope.account(account)) {
      ref
          .read(accountScopeProvider.notifier)
          .select(AccountScope.account(account));
    }
    ref
        .read(selectedViewProvider.notifier)
        .select(
          MailView.unifiedInbox.withScope(ref.read(accountScopeProvider)),
        );
  }

  @override
  Widget build(BuildContext context) => widget.child;
}
