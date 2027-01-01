import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/push/device_push.dart';
import '../accounts/account_scope.dart';
import '../auth/session_controller.dart';
import '../compose/compose_draft.dart';
import '../compose/compose_screen.dart' show ComposeScreen, openComposer;
import '../compose/format_default.dart';
import '../shell/home_shell.dart' show kMediumWidth;
import '../shell/mail_shortcuts.dart' show searchFocusProvider;
import 'compose_actions.dart';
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
    if (o.show == 'search') return _search();
    if (o.show == 'starred') return _folder(Folder.starred);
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
    if (o.reply case final reply?) unawaited(_finish(thread, o.subject, reply));
  }

  /// The composer with an answer from a notification that was not sent.
  Future<void> _finish(String thread, String subject, UnsentReply r) async {
    MessageRow? msg;
    String? body;
    try {
      final api = ref.read(apiProvider);
      final rows = await api.thread(thread);
      body = (await api.message(r.messageId)).text;
      msg = rows.where((m) => m.id == r.messageId).firstOrNull;
    } on ApiException {
      // Still no server: at least the text.
    }
    if (!mounted) return;
    if (msg != null) {
      return replyToMessage(
        context,
        ref,
        msg,
        all: false,
        bodyText: body,
        unsent: r,
      );
    }
    await openComposer(
      context,
      ComposeDraft(
        subject: ComposeDraft.replySubject(subject),
        inReplyToMessage: r.messageId,
        format: ref.read(defaultBodyFormatProvider),
      ).unsent(r.text, r.clientId),
    );
  }

  /// Back to the list. A message being written stays open.
  void _toList() =>
      Navigator.of(context)
          .popUntil((r) => r.isFirst || r.settings.name == ComposeScreen.route);

  void _folder(Folder f) {
    _toList();
    ref.read(selectedThreadProvider.notifier).select(null);
    ref.read(selectedViewProvider.notifier).selectFolder(f);
  }

  void _search() {
    _folder(Folder.inbox);
    WidgetsBinding.instance
      ..addPostFrameCallback((_) {
        if (!mounted || !(ModalRoute.of(context)?.isCurrent ?? true)) return;
        ref.read(searchFocusProvider).requestFocus();
      })
      ..ensureVisualUpdate();
  }

  void _inbox(String? account) {
    _toList();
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
