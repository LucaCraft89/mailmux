import '../ai/ai.dart';
import '../../core/haptics.dart';
import '../../core/motion/motion.dart';

import 'dart:async';
import 'dart:math';

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/files/file_saver.dart';
import '../../core/api/models.dart';
import '../../core/prefs/ui_prefs.dart';
import '../../core/util/dates.dart';
import '../../core/util/find_text.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../accounts/address_picker.dart';
import '../auth/session_controller.dart';
import 'attachments.dart';
import 'compose_actions.dart';
import 'destroy.dart';
import 'html_view.dart' show mailSide;
import 'message_text.dart';
import 'print_mail.dart';
import 'read_aloud_bar.dart';
import 'read_receipt.dart';
import 'mail_actions.dart';
import 'labels.dart';
import 'tabs.dart';
import 'mail_controllers.dart';
import 'message_details.dart';
import 'mail_view.dart';
import '../settings/rules_screen.dart';
import 'sender_notices.dart';
import 'senders.dart';
import 'source_screen.dart';
import '../settings/contacts_screen.dart' show editContact;
import 'after_action.dart';
import 'arrange.dart';
import 'mute.dart';
import 'notes.dart';
import 'snooze.dart';
import 'thread_actions.dart';
import 'thread_list.dart' show copyLoginCode;
import 'signed_mail.dart';
import 'trust_badge.dart';
import 'booking_card.dart';
import 'bounce_card.dart';
import 'certified_mail.dart';
import 'parcel_card.dart';
import 'plan_card.dart';
import 'find_bar.dart';
import 'follow_ups.dart';
import 'invite_card.dart';
import 'unsubscribe.dart';
import '../../core/speech/speaker.dart';
import '../../core/toast/toast.dart';
import '../../core/toast/toast_host.dart';
import '../shell/layout_prefs.dart';
import '../theme/theme_settings.dart';
import '../../core/widgets/loading.dart';

/// Phone layout: the thread as its own route.
class ThreadScreen extends ConsumerStatefulWidget {
  const ThreadScreen({super.key, required this.threadId, this.subject});
  final String threadId;
  final String? subject;

  /// The route of a conversation.
  static Route<void> route(ThreadSummary t) => MaterialPageRoute<void>(
    builder: (_) => ThreadScreen(threadId: t.id, subject: t.subject),
  );

  @override
  ConsumerState<ThreadScreen> createState() => _ThreadScreenState();
}

class _ThreadScreenState extends ConsumerState<ThreadScreen> {
  /// What comes after this conversation, as of when the list still had it.
  ThreadSummary? _after;

  void _done() {
    final nav = Navigator.of(context);
    switch (_after) {
      case final t?:
        nav.pushReplacement(ThreadScreen.route(t));
      case null:
        nav.maybePop();
    }
  }

  @override
  Widget build(BuildContext context) {
    final threadId = widget.threadId;
    final subject = widget.subject;
    final items = ref.watch(
      threadListProvider(ref.watch(selectedViewProvider))
          .select((s) => s.items),
    );
    final after = ref.watch(afterActionProvider);
    if (items.any((t) => t.id == threadId)) {
      _after = neighbourOf(items, {threadId}, after);
    }
    final msgs = ref.watch(threadMessagesProvider(threadId)).value;
    final starred = msgs?.any((m) => m.isFlagged) ?? false;
    return KeepBarFree(
      child: Scaffold(
        appBar: AppBar(
          actions: [
            if (msgs != null && msgs.isNotEmpty)
              ThreadToolbar(
                threadId: threadId,
                latest: newestMessage(msgs),
                accountIds: {for (final m in msgs) m.accountId},
                starred: starred,
                onStar: () async {
                  Haptics.tick(ref);
                  try {
                    await setThreadStar(
                      ref.read(apiProvider),
                      threadId,
                      !starred,
                    );
                    ref.invalidate(threadMessagesProvider(threadId));
                  } on ApiException catch (e) {
                    if (context.mounted) {
                      context.toasts.error(describeError(context.l10n, e));
                    }
                  }
                },
                onMarkedUnread: () => Navigator.of(context).maybePop(),
                onDone: _done,
              ),
          ],
        ),
        body: ThreadView(
          threadId: threadId,
          showHeader: false,
          subject: subject,
        ),
      ),
    );
  }
}

/// Messages of one thread; newest (and unread) expanded, marks read on open.
class ThreadView extends ConsumerStatefulWidget {
  const ThreadView({
    super.key,
    required this.threadId,
    this.showHeader = true,
    this.subject,
    this.onClose,
    this.closeIcon = Icons.close,
  });
  final String threadId;
  final bool showHeader;

  /// Known before the messages are.
  final String? subject;
  final VoidCallback? onClose;

  /// A back arrow when the conversation took the list's place.
  final IconData closeIcon;

  @override
  ConsumerState<ThreadView> createState() => _ThreadViewState();
}

class _ThreadViewState extends ConsumerState<ThreadView> {
  final _expanded = <String>{};
  bool _initialised = false;
  bool _markedRead = false;

  // Find in conversation.
  final _findFocus = FocusNode(debugLabel: 'find');
  String _query = '';
  FindOpen? _findOpen;

  /// The match looked at, and how many times the user went to one.
  ({String id, int n})? _here;
  int _step = 0;
  int _taken = 0;

  /// Messages that show the older mail they quote.
  final _whole = <String>{};
  final _counts = <String, (MessageBody, String, bool, int)>{};

  /// What the list has built, by place.
  final _built = <int, BuildContext>{};

  @override
  void initState() {
    super.initState();
    HardwareKeyboard.instance.addHandler(_onKey);
  }

  @override
  void dispose() {
    HardwareKeyboard.instance.removeHandler(_onKey);
    _findFocus.dispose();
    super.dispose();
  }

  bool _onKey(KeyEvent e) {
    final kb = HardwareKeyboard.instance;
    if (e is! KeyDownEvent ||
        e.logicalKey != LogicalKeyboardKey.keyF ||
        !(kb.isControlPressed || kb.isMetaPressed) ||
        kb.isAltPressed ||
        kb.isShiftPressed ||
        !mounted ||
        !(ModalRoute.of(context)?.isCurrent ?? true)) {
      return false;
    }
    if (ref.read(findOpenProvider(widget.threadId))) {
      _findFocus.requestFocus();
    } else {
      _findOpen?.set(true);
    }
    return true;
  }

  int _count(MessageRow m, MessageBody body) {
    final whole = _whole.contains(m.id);
    if (_counts[m.id] case (final b, final q, final w, final n)
        when identical(b, body) && q == _query && w == whole) {
      return n;
    }
    final shown = shownOf(
      html: body.html,
      text: body.text,
      fold: !isForwardSubject(m.subject),
      whole: whole,
    );
    final n = countOf(
      shown.html == null
          ? findInText(shown.text, [_query])
          : findInHtml(shown.html!, [_query]),
    );
    _counts[m.id] = (body, _query, whole, n);
    return n;
  }

  void _closeFind() {
    _findOpen?.set(false);
    setState(() {
      _query = '';
      _here = null;
    });
  }

  void _goTo(List<MessageRow> msgs, ({String id, int n}) to) {
    setState(() {
      _here = to;
      _step++;
      _expanded.add(to.id);
    });
    unawaited(_bring(1 + msgs.indexWhere((m) => m.id == to.id)));
  }

  /// Scrolls until the list has built its item [i]; the mail does the rest.
  Future<void> _bring(int i) async {
    final step = _step;
    for (var tries = 0; tries < 400; tries++) {
      if (!mounted || step != _step || _built.isEmpty) return;
      if (_built.containsKey(i)) return;
      final up = i < _built.keys.reduce(min);
      final p = Scrollable.maybeOf(_built.values.first)?.position;
      if (p == null) return;
      final to = (p.pixels + (up ? -0.8 : 0.8) * p.viewportDimension).clamp(
        p.minScrollExtent,
        p.maxScrollExtent,
      );
      if (to == p.pixels) return;
      p.jumpTo(to);
      await WidgetsBinding.instance.endOfFrame;
    }
  }

  /// The bar, once the messages are there.
  Widget _findBar(List<MessageRow> msgs) {
    final found = <({String id, int n})>[];
    var searching = false;
    var more = false;
    if (_query.isNotEmpty) {
      for (final m in msgs) {
        final body = ref.watch(messageBodyProvider(m.id));
        if (body.value case final b?) {
          final n = _count(m, b);
          more |= n == maxFound;
          for (var i = 0; i < n; i++) {
            found.add((id: m.id, n: i));
          }
        } else {
          searching |= body.isLoading;
        }
      }
    }
    final at = found.indexWhere((f) => f == _here);
    if (at < 0 && found.isNotEmpty) {
      // First in what is open already.
      final open = found.where((f) => _expanded.contains(f.id)).firstOrNull;
      if (open != null || !searching) {
        final query = _query;
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (mounted && query == _query) _goTo(msgs, open ?? found.first);
        });
      }
    }
    return FindBar(
      focus: _findFocus,
      at: at + 1,
      all: found.length,
      searching: searching,
      more: more,
      onQuery: (q) => setState(() {
        _query = q;
        _here = null;
      }),
      onStep: (by) {
        if (found.isEmpty) return;
        _goTo(msgs, found[(max(at, 0) + by) % found.length]);
      },
      onClose: _closeFind,
    );
  }

  void _initFrom(List<MessageRow> msgs) {
    if (_initialised || msgs.isEmpty) return;
    _initialised = true;
    _expanded
      ..add(msgs.last.id)
      ..addAll(msgs.where((m) => !m.isSeen).map((m) => m.id));
  }

  Future<void> _markRead(List<MessageRow> msgs) async {
    if (_markedRead) return;
    _markedRead = true;
    final unread = msgs.where((m) => !m.isSeen).toList();
    if (unread.isEmpty) return;
    final api = ref.read(apiProvider);
    final view = ref.read(selectedViewProvider);
    ref
        .read(threadListProvider(view).notifier)
        .markReadLocally(widget.threadId);
    for (final m in unread) {
      try {
        await api.setFlags(m.id, thread: widget.threadId, seen: true);
      } on ApiException {
        // Non-fatal; the next refresh shows the true state.
      }
    }
  }

  Future<void> _toggleMessageStar(MessageRow m) async {
    Haptics.tick(ref);
    try {
      await ref
          .read(apiProvider)
          .setFlags(m.id, thread: widget.threadId, flagged: !m.isFlagged);
      ref.invalidate(threadMessagesProvider(widget.threadId));
    } on ApiException catch (e) {
      if (mounted) _snack(describeError(context.l10n, e));
    }
  }

  void _snack(String s) => context.toasts.show(s);

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final async = ref.watch(threadMessagesProvider(widget.threadId));
    return async.when(
      // What is read stays while it is asked for anew, on any change.
      skipLoadingOnReload: true,
      skipError: true,
      loading: () => const Loading(),
      error: (e, _) => Center(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 32),
              child: Text(describeError(l, e), textAlign: TextAlign.center),
            ),
            const SizedBox(height: 12),
            FilledButton.tonal(
              onPressed: () =>
                  ref.invalidate(threadMessagesProvider(widget.threadId)),
              child: Text(l.retry),
            ),
          ],
        ),
      ),
      data: (msgs) {
        _initFrom(msgs);
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (mounted) unawaited(_markRead(msgs));
        });
        final subject = msgs.isEmpty ? widget.subject ?? '' : msgs.last.subject;
        final phone = isPhoneWidth(context);
        final anyFlagged = msgs.any((m) => m.isFlagged);
        final finding = ref.watch(findOpenProvider(widget.threadId));
        _findOpen = ref.read(findOpenProvider(widget.threadId).notifier);
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (widget.showHeader)
              Padding(
                padding: const EdgeInsets.fromLTRB(20, 12, 8, 4),
                child: LayoutBuilder(
                  builder: (context, room) => Row(
                    children: [
                      Expanded(
                        child: Text(
                          subject.isEmpty ? l.noSubject : subject,
                          style: Theme.of(context).textTheme.titleLarge,
                          maxLines: 2,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                      if (msgs.isNotEmpty)
                        ThreadToolbar(
                          threadId: widget.threadId,
                          room: room.maxWidth,
                          latest: newestMessage(msgs),
                          accountIds: {for (final m in msgs) m.accountId},
                          starred: anyFlagged,
                          onStar: () async {
                            Haptics.tick(ref);
                            try {
                              await setThreadStar(
                                ref.read(apiProvider),
                                widget.threadId,
                                !anyFlagged,
                              );
                              ref.invalidate(
                                threadMessagesProvider(widget.threadId),
                              );
                            } on ApiException catch (e) {
                              if (context.mounted) _snack(describeError(l, e));
                            }
                          },
                          onMarkedUnread: widget.onClose,
                        ),
                      if (widget.onClose != null)
                        MotionIconButton(
                          key: const Key('thread.close'),
                          tooltip: l.close,
                          icon: widget.closeIcon,
                          onPressed: widget.onClose,
                        ),
                    ],
                  ),
                ),
              ),
            if (finding) _findBar(msgs),
            Expanded(
              child: FindHere(
                query: finding ? _query : '',
                messageId: _here?.id,
                at: _here?.n ?? 0,
                step: _step,
                take: (step) {
                  if (step <= _taken) return false;
                  _taken = step;
                  return true;
                },
                onWhole: (id, whole) =>
                    setState(() => whole ? _whole.add(id) : _whole.remove(id)),
                child: ListView.builder(
                  padding: phone
                      ? EdgeInsets.only(
                          bottom: 24 + MediaQuery.viewPaddingOf(context).bottom,
                        )
                      : const EdgeInsets.fromLTRB(12, 4, 12, 24),
                  itemCount: msgs.length + 1,
                  itemBuilder: (context, i) {
                    if (i == 0) {
                      return _Built(
                        index: 0,
                        all: _built,
                        child: () {
                          final summary = msgs.every((m) => m.isDraft)
                              ? const SizedBox.shrink()
                              : SummaryCard(
                                  threadId: widget.threadId,
                                  newest: newestMessage(msgs)!.id,
                                );
                          return Column(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: [
                              if (!widget.showHeader)
                                Padding(
                                  padding: const EdgeInsets.fromLTRB(
                                    16,
                                    4,
                                    16,
                                    8,
                                  ),
                                  child: SelectableText(
                                    subject.isEmpty ? l.noSubject : subject,
                                    key: const Key('thread.subject'),
                                    style: Theme.of(context)
                                        .textTheme
                                        .titleLarge,
                                  ),
                                ),
                              Padding(
                                padding: EdgeInsets.symmetric(
                                  horizontal: phone ? 12 : 0,
                                ),
                                child: Column(
                                  crossAxisAlignment:
                                      CrossAxisAlignment.stretch,
                                  children: [
                                    if (msgs.firstOrNull?.threadNote
                                        case final note? when note.isNotEmpty)
                                      NoteCard(
                                        threadId: widget.threadId,
                                        note: note,
                                      ),
                                    summary,
                                  ],
                                ),
                              ),
                            ],
                          );
                        }(),
                      );
                    }
                    final m = msgs[i - 1];
                    final open = _expanded.contains(m.id);
                    return _Built(
                      key: ValueKey(m.id),
                      index: i,
                      all: _built,
                      child: MessageCard(
                        message: m,
                        expanded: open,
                        onToggle: () => setState(
                          () => open
                              ? _expanded.remove(m.id)
                              : _expanded.add(m.id),
                        ),
                        onStar: () => _toggleMessageStar(m),
                        onSplit: i == 1 || m.isDraft
                            ? null
                            : () => splitConversation(
                                context,
                                ref,
                                threadId: widget.threadId,
                                messageId: m.id,
                              ),
                      ),
                    );
                  },
                ),
              ),
            ),
          ],
        );
      },
    );
  }
}

/// Keeps itself in [all] while the list has it.
class _Built extends StatefulWidget {
  const _Built({
    super.key,
    required this.index,
    required this.all,
    required this.child,
  });
  final int index;
  final Map<int, BuildContext> all;
  final Widget child;

  @override
  State<_Built> createState() => _BuiltState();
}

class _BuiltState extends State<_Built> {
  void _leave(int i) {
    if (identical(widget.all[i], context)) widget.all.remove(i);
  }

  @override
  void didUpdateWidget(_Built old) {
    super.didUpdateWidget(old);
    if (old.index != widget.index) _leave(old.index);
  }

  @override
  void dispose() {
    _leave(widget.index);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    widget.all[widget.index] = context;
    return widget.child;
  }
}

/// The conversation's action buttons, as picked in Customize: the ones that
/// fit are buttons, the rest (and any the user left out) are in a menu.
class ThreadToolbar extends ConsumerWidget {
  const ThreadToolbar({
    super.key,
    required this.threadId,
    required this.accountIds,
    required this.starred,
    required this.onStar,
    this.latest,
    this.onMarkedUnread,
    this.onDone,
    this.room,
  });

  final String threadId;

  /// Width the toolbar shares with the subject, if not the window's.
  final double? room;

  /// What Reply, Reply all and Forward act on.
  final MessageRow? latest;
  final Set<String> accountIds;
  final bool starred;
  final VoidCallback onStar;

  /// Called after "Mark as unread" (the pane should close, or it would mark
  /// the conversation read again).
  final VoidCallback? onMarkedUnread;

  /// Called after an action that takes the conversation out of the folder
  /// (the phone screen goes back to the list).
  final VoidCallback? onDone;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final view = ref.watch(selectedViewProvider);
    final muted = latest?.threadMuted ?? false;
    bool usable(MailAction a) =>
        actionApplies(a, view) &&
        (!a.composes || latest != null) &&
        (a != MailAction.tab || ref.watch(canMoveToTabProvider));
    final chosen = [
      for (final a in ref.watch(toolbarActionsProvider))
        if (usable(a)) a,
    ];
    final rest = [
      for (final a in placeableActions)
        if (usable(a) && !chosen.contains(a)) a,
    ];
    // Room for buttons: what is left of the window after the subject.
    final width = room ?? MediaQuery.sizeOf(context).width;
    final destroy = destroyButtons(
      context,
      ref,
      view: view,
      threadIds: [threadId],
      accountIds: accountIds,
      keyPrefix: 'action',
      onDone: onDone,
    );
    final fit = width < 600
        ? 3 - destroy.length
        : (width < 1000 ? 4 : chosen.length);
    final shown = chosen.take(fit).toList();
    final menu = [...chosen.skip(fit), ...rest];

    Future<void> run(MailAction a) async {
      switch (a) {
        case MailAction.star:
          onStar();
        case MailAction.toggleRead:
          await markThreadUnread(context, ref, threadId);
          onMarkedUnread?.call();
        case MailAction.reply || MailAction.replyAll:
          await replyToMessage(
            context,
            ref,
            latest!,
            all: a == MailAction.replyAll,
          );
        case MailAction.forward || MailAction.forwardAttachment:
          await forwardMessage(
            context,
            ref,
            latest!,
            asAttachment: a == MailAction.forwardAttachment,
          );
        case MailAction.snooze:
          await snoozeWithPicker(
            context,
            ref,
            threadIds: [threadId],
            onDone: view.folder == Folder.inbox ? onDone : null,
          );
        case MailAction.mute:
          final leaves = !muted && view.folder == Folder.inbox;
          await runMute(context, ref, threadIds: [threadId], mute: !muted);
          if (leaves) onDone?.call();
        case MailAction.label:
          await pickLabels(context, ref, threadIds: [threadId]);
        case MailAction.tab:
          if (await moveToTab(context, ref, threadIds: [threadId])) {
            onDone?.call();
          }
        case MailAction.move:
          final target = await pickMoveTarget(context, accountIds: accountIds);
          if (target == null || !context.mounted) return;
          onDone?.call();
          await runThreadAction(
            context,
            ref,
            threadIds: [threadId],
            op: ThreadOp.move,
            target: target,
          );
        default:
          final op = opFor(a, view);
          if (op == null) return;
          onDone?.call();
          await runThreadAction(context, ref, threadIds: [threadId], op: op);
      }
    }

    // In an open conversation everything has been read: offer "unread".
    IconData icon(MailAction a) =>
        actionIcon(a, view, starred: starred, muted: muted);
    String label(MailAction a) =>
        actionLabel(l, a, view, starred: starred, muted: muted);

    final viewLabel = ref.watch(viewLabelProvider);
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        if (viewLabel != null)
          unlabelButton(context, ref, viewLabel, [threadId], 'action', onDone),
        if (view.isLabel)
          MotionIconButton(
            key: const Key('action.removeLabel'),
            tooltip: l.actionRemoveLabel,
            icon: Icons.label_off_outlined,
            onPressed: () {
              onDone?.call();
              removeViewLabel(context, ref, [threadId]);
            },
          ),
        if (view.folder == Folder.snoozed)
          MotionIconButton(
            key: const Key('action.unsnooze'),
            tooltip: l.actionUnsnooze,
            icon: Icons.alarm_off,
            onPressed: () {
              onDone?.call();
              runSnooze(context, ref, threadIds: [threadId], until: null);
            },
          ),
        ...destroy,
        for (final a in shown)
          if (a == MailAction.star)
            IconButton(
              key: const Key('action.star'),
              tooltip: label(a),
              isSelected: starred,
              icon: PopOnChange(
                value: starred,
                child: const Icon(Icons.star_border),
              ),
              selectedIcon: PopOnChange(
                value: starred,
                child: Icon(Icons.star, color: Colors.amber.shade700),
              ),
              onPressed: onStar,
            )
          else
            MotionIconButton(
              key: Key('action.${_key(a, view)}'),
              tooltip: label(a),
              icon: icon(a),
              onPressed: () => run(a),
            ),
        if (menu.isNotEmpty || latest != null)
          PopupMenuButton<Object>(
            key: const Key('action.more'),
            tooltip: l.moreActions,
            icon: const Icon(Icons.more_vert),
            onSelected: (v) {
              if (v is MailAction) {
                run(v);
              } else if (v == #find) {
                ref.read(findOpenProvider(threadId).notifier).set(true);
              } else if (v == #note) {
                editNote(
                  context,
                  ref,
                  threadId: threadId,
                  note: latest?.threadNote ?? '',
                );
              } else if (v == #senderNotice) {
                chooseSenderNotice(context, ref, latest!.fromAddr);
              } else if (latest case final m?) {
                // Mail like this: from the same sender.
                editRule(
                  context,
                  ref,
                  query: 'from:${m.fromAddr}',
                  accountId: m.accountId,
                );
              }
            },
            itemBuilder: (_) => [
              for (final a in menu)
                PopupMenuItem(
                  key: Key('menu.${_key(a, view)}'),
                  value: a,
                  child: ListTile(
                    contentPadding: EdgeInsets.zero,
                    leading: Icon(icon(a)),
                    title: Text(label(a)),
                  ),
                ),
              if (latest?.threadNote case final note?)
                PopupMenuItem(
                  key: const Key('menu.note'),
                  value: #note,
                  child: ListTile(
                    contentPadding: EdgeInsets.zero,
                    leading: const Icon(Icons.sticky_note_2_outlined),
                    title: Text(note.isEmpty ? l.noteAdd : l.noteEdit),
                  ),
                ),
              if (latest != null)
                PopupMenuItem(
                  key: const Key('menu.find'),
                  value: #find,
                  child: ListTile(
                    contentPadding: EdgeInsets.zero,
                    leading: const Icon(Icons.find_in_page_outlined),
                    title: Text(l.findInThread),
                  ),
                ),
              if (latest != null &&
                  ref.read(singleAddressesProvider) &&
                  !(ref
                          .read(accountByIdProvider)[latest!.accountId]
                          ?.isMe(latest!.fromAddr) ??
                      false))
                PopupMenuItem(
                  key: const Key('menu.senderNotice'),
                  value: #senderNotice,
                  child: ListTile(
                    contentPadding: EdgeInsets.zero,
                    leading: const Icon(Icons.notifications_outlined),
                    title: Text(l.senderNotice),
                  ),
                ),
              if (latest != null)
                PopupMenuItem(
                  key: const Key('menu.createRule'),
                  value: #createRule,
                  child: ListTile(
                    contentPadding: EdgeInsets.zero,
                    leading: const Icon(Icons.filter_alt_outlined),
                    title: Text(l.createRule),
                  ),
                ),
            ],
          ),
      ],
    );
  }

  /// Test keys follow what the button does (`inbox` for Archive in Trash).
  static String _key(MailAction a, MailView view) =>
      opFor(a, view)?.name ?? a.id;
}

class MessageCard extends ConsumerWidget {
  const MessageCard({
    super.key,
    required this.message,
    required this.expanded,
    required this.onToggle,
    required this.onStar,
    this.onSplit,
  });

  final MessageRow message;
  final bool expanded;
  final VoidCallback onToggle;
  final VoidCallback onStar;

  /// Null for the first message: the others hang off it.
  final VoidCallback? onSplit;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final l = context.l10n;
    final locale = Localizations.localeOf(context).toLanguageTag();
    final account = ref.watch(accountByIdProvider)[message.accountId];
    final initial = message.fromLabel.isEmpty
        ? '?'
        : message.fromLabel.characters.first.toUpperCase();

    final phone = isPhoneWidth(context);
    return Card.outlined(
      margin: phone ? EdgeInsets.zero : const EdgeInsets.symmetric(vertical: 4),
      // The mail gets the whole width of a phone.
      shape: phone ? Border(top: BorderSide(color: cs.outlineVariant)) : null,
      clipBehavior: Clip.antiAlias,
      child: AnimatedSize(
        duration: const Duration(milliseconds: 250),
        curve: Curves.easeOutCubic,
        alignment: Alignment.topCenter,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            InkWell(
              onTap: onToggle,
              child: Padding(
                padding: const EdgeInsets.fromLTRB(12, 10, 4, 10),
                child: Row(
                  children: [
                    CircleAvatar(
                      radius: 18,
                      backgroundColor: Color(
                        account?.colorValue ?? colorForId(message.accountId),
                      ).withValues(alpha: 0.2),
                      child: Text(initial),
                    ),
                    const SizedBox(width: 12),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            message.fromLabel,
                            style: theme.textTheme.titleSmall?.copyWith(
                              fontWeight: message.isSeen
                                  ? FontWeight.w500
                                  : FontWeight.w700,
                            ),
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                          if (expanded)
                            RecipientsLine(message: message)
                          else
                            Text(
                              message.snippet,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: theme.textTheme.bodySmall?.copyWith(
                                color: cs.onSurfaceVariant,
                              ),
                            ),
                        ],
                      ),
                    ),
                    if (message.hasAttachments)
                      const Icon(Icons.attach_file, size: 16),
                    const SizedBox(width: 4),
                    Text(
                      expanded
                          ? formatFullDate(message.date, locale: locale)
                          : formatRelativeDate(message.date, locale: locale),
                      style: theme.textTheme.labelSmall,
                    ),
                    IconButton(
                      tooltip: message.isFlagged ? l.unstar : l.star,
                      isSelected: message.isFlagged,
                      icon: PopOnChange(
                        value: message.isFlagged,
                        child: const Icon(Icons.star_border, size: 20),
                      ),
                      selectedIcon: PopOnChange(
                        value: message.isFlagged,
                        child: Icon(
                          Icons.star,
                          size: 20,
                          color: Colors.amber.shade700,
                        ),
                      ),
                      onPressed: onStar,
                    ),
                  ],
                ),
              ),
            ),
            if (expanded)
              _MessageBodySection(message: message, onSplit: onSplit),
          ],
        ),
      ),
    );
  }
}

/// Saves [message] as it came. [context] is that of the screen with the button:
/// the conversation under it may have gone from the list meanwhile.
Future<void> _saveOriginal(BuildContext context, MessageRow message) async {
  final api = ProviderScope.containerOf(
    context,
    listen: false,
  ).read(apiProvider);
  final l = context.l10n;
  final toasts = context.toasts;
  try {
    final bytes = await api.messageRaw(message.id);
    final name = message.subject.trim().characters.take(80).toString();
    final path = await saveBytes('${name.isEmpty ? 'mail' : name}.eml', bytes);
    toasts.show(path == null ? l.downloadStarted : l.savedTo(path));
  } on ApiException catch (e) {
    toasts.error(describeError(l, e));
  } catch (_) {
    toasts.error(l.errorUnexpected);
  }
}

class _MessageBodySection extends ConsumerStatefulWidget {
  const _MessageBodySection({required this.message, this.onSplit});
  final MessageRow message;
  final VoidCallback? onSplit;

  @override
  ConsumerState<_MessageBodySection> createState() =>
      _MessageBodySectionState();
}

class _MessageBodySectionState extends ConsumerState<_MessageBodySection> {
  MessageRow get message => widget.message;

  /// The user asked for this message's remote images.
  bool _images = false;

  /// In its own colours on a dark screen; null: as the settings say.
  bool? _ownColors;

  /// As wide as on a computer; null: as the settings say.
  bool? _wide;

  /// Senders whose images always show, synced (`images.<address>`: true).
  List<String> get _alwaysPath => [
    'images',
    message.fromAddr.trim().toLowerCase(),
  ];

  void _setAlways(bool on) {
    if (!on) setState(() => _images = false);
    ref.read(uiPrefsProvider.notifier).set(_alwaysPath, on ? true : null);
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final async = ref.watch(messageBodyProvider(message.id));
    final inSpam = message.mailboxes.any((m) => m.startsWith('spam:'));
    final always =
        ref.watch(uiPrefsProvider.select((p) => p.at(_alwaysPath))) == true;
    final askImages = ref.watch(askImagesProvider);
    // A scammer would learn that the address is in use, and a forged sender is
    // not the one always allowed: the user can still ask.
    final level = async.value?.trust?.level;
    final auto =
        (askImages ? always && level != 'caution' : level != 'suspicious') &&
        level != 'suspicious' &&
        !inSpam &&
        (async.value?.remoteContentBlocked ?? false);
    // The message stays on screen while its images load.
    final withImages = _images || auto
        ? ref.watch(messageWithImagesProvider(message.id))
        : null;
    final highlight = ref.watch(
      threadListProvider(ref.watch(selectedViewProvider))
          .select((s) => s.highlight),
    );

    final phone = isPhoneWidth(context);
    final dark = Theme.of(context).brightness == Brightness.dark;
    final own = _ownColors ?? (dark && !ref.watch(darkMailProvider));
    final bool wide = _wide ?? ref.watch(wideMailProvider);
    return Padding(
      padding: phone
          ? const EdgeInsets.only(bottom: 12)
          : const EdgeInsets.fromLTRB(16, 0, 16, 12),
      child: async.when(
        loading: () => const Padding(
          padding: EdgeInsets.all(24),
          child: Center(
            child: SizedBox.square(dimension: 36, child: LoadingIndicator()),
          ),
        ),
        error: (e, _) =>
            Text(describeError(l, e), style: TextStyle(color: cs.error)),
        data: (plain) {
          final body = withImages?.value ?? plain;
          final loadingImages = withImages?.isLoading ?? false;
          final flat = TextButton.styleFrom(padding: EdgeInsets.zero);
          final signature = body.signature == null
              ? null
              : SignatureLine(
                  encryption: body.encryption,
                  signature: body.signature!,
                  messageId: message.id,
                  from: message.fromAddr,
                );
          final certified = body.certified;
          // Of certified mail, those of the message in the envelope.
          final inside = certified?.hasInside ?? false;
          final files = shownFiles(
            inside ? certified!.attachments : body.attachments,
          );
          final ownAddress = (ref.watch(accountsProvider).value ?? const [])
              .any((a) => a.isMe(message.fromAddr));
          // Not for likely scams: it would only confirm the address.
          final unsubscribe =
              inSpam || ownAddress || body.trust?.level == 'suspicious'
              ? null
              : unsubscribeWay(body.listUnsubscribe);
          return Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            // Everything but the mail itself keeps its distance to the edges.
            children: _besides(phone, [
              if (inSpam && body.spamFiltered)
                Padding(
                  key: Key('spamFiltered.${message.id}'),
                  padding: const EdgeInsets.only(bottom: 8),
                  child: Material(
                    color: cs.surfaceContainerHigh,
                    borderRadius: Corners.of(context, 12),
                    child: Padding(
                      padding: const EdgeInsetsDirectional.fromSTEB(
                        12,
                        4,
                        4,
                        4,
                      ),
                      child: Row(
                        children: [
                          const Icon(Icons.report_outlined),
                          const SizedBox(width: 12),
                          Expanded(child: Text(l.spamFiltered)),
                          if (message.threadId case final thread?)
                            TextButton(
                              key: Key('notSpam.${message.id}'),
                              onPressed: () => runThreadAction(
                                context,
                                ref,
                                threadIds: [thread],
                                op: ThreadOp.inbox,
                              ),
                              child: Text(l.notSpam),
                            ),
                        ],
                      ),
                    ),
                  ),
                ),
              if (body.trust case final trust?)
                TrustBanner(trust: trust, messageId: message.id),
              if (certified != null)
                CertifiedCard(
                  certified: certified,
                  messageId: message.id,
                  envelope: shownFiles(body.attachments),
                  scanned: body.virusScan,
                  signature: certified.verified ? signature : null,
                ),
              if (body.encryption case final e? when e.opened)
                EncryptionLine(subject: e.subject),
              if (!(inside && certified!.verified)) ?signature,
              if (body.code case final code?
                  when !inSpam &&
                      body.trust?.level != 'suspicious' &&
                      body.trust?.level != 'caution')
                Align(
                  alignment: AlignmentDirectional.centerStart,
                  child: Padding(
                    padding: const EdgeInsets.only(bottom: 8),
                    child: FilledButton.tonalIcon(
                      key: Key('messageCode.${message.id}'),
                      onPressed: () => copyLoginCode(context, code),
                      icon: const Icon(Icons.content_copy, size: 18),
                      label: Text(l.copyCode(code)),
                    ),
                  ),
                ),
              if (body.bounce case final bounce?)
                BounceCard(
                  bounce: bounce,
                  onSendAgain: bounce.message == null
                      ? null
                      : (to) =>
                            sendAgain(context, ref, bounce.message!, to: to),
                ),
              FollowUpLine(messageId: message.id),
              if (body.readBy.isNotEmpty) ReadByLine(readers: body.readBy),
              if (body.opens case final opens?)
                OpensLine(messageId: message.id, opens: opens),
              if (body.receiptTo case final to?)
                ReceiptRequestCard(message: message, to: to),
              if (body.invite case final invite?)
                InviteCard(
                  invite: invite,
                  auto: body.autoCalendar,
                  // Not for likely scams: it would only confirm the address.
                  messageId: inSpam || body.trust?.level == 'suspicious'
                      ? null
                      : message.id,
                ),
              for (final (n, booking) in body.bookings.indexed)
                BookingCard(
                  booking: booking,
                  index: n,
                  auto: body.autoCalendar,
                  messageId: inSpam || body.trust?.level == 'suspicious'
                      ? null
                      : message.id,
                ),
              if (!inSpam &&
                  body.trust?.level != 'suspicious' &&
                  body.parcels.isNotEmpty)
                ParcelCard(parcels: body.parcels),
              if (!inSpam && body.trust?.level != 'suspicious')
                for (final (n, plan) in body.plans.indexed)
                  if (!PlanCard.isPast(plan))
                    PlanCard(
                      plan: plan,
                      index: n,
                      messageId: message.id,
                      subject: message.subject,
                    ),
              if (unsubscribe != null)
                Align(
                  alignment: AlignmentDirectional.centerStart,
                  child: TextButton.icon(
                    key: Key('unsubscribe.${message.id}'),
                    onPressed: () => unsubscribeFrom(
                      context,
                      ref,
                      messageId: message.id,
                      accountId: message.accountId,
                      address: message.fromAddr,
                      name: message.fromLabel,
                      way: unsubscribe,
                    ),
                    icon: const Icon(Icons.unsubscribe_outlined, size: 18),
                    label: Text(l.unsubscribe),
                  ),
                ),
              if (body.remoteContentBlocked &&
                  (!auto || (withImages?.hasError ?? false)))
                Padding(
                  padding: const EdgeInsets.only(bottom: 8),
                  child: Material(
                    color: cs.surfaceContainerHigh,
                    borderRadius: Corners.of(context, 12),
                    child: Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 12,
                        vertical: 8,
                      ),
                      child: Row(
                        children: [
                          Icon(
                            Icons.image_not_supported_outlined,
                            size: 18,
                            color: cs.onSurfaceVariant,
                          ),
                          const SizedBox(width: 8),
                          Expanded(
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Text(
                                  withImages?.hasError ?? false
                                      ? describeError(l, withImages!.error!)
                                      : l.remoteImagesBlocked,
                                  style: Theme.of(context).textTheme.bodySmall,
                                ),
                                Wrap(
                                  spacing: 16,
                                  children: [
                                    TextButton(
                                      key: Key('showImages.${message.id}'),
                                      style: flat,
                                      onPressed: loadingImages
                                          ? null
                                          : () => withImages != null
                                                ? ref.invalidate(
                                                    messageWithImagesProvider(
                                                      message.id,
                                                    ),
                                                  )
                                                : setState(
                                                    () => _images = true,
                                                  ),
                                      child: Text(l.showImages),
                                    ),
                                    if (askImages &&
                                        !always &&
                                        !inSpam &&
                                        body.trust?.level != 'suspicious' &&
                                        message.fromAddr.contains('@'))
                                      TextButton(
                                        key: Key('alwaysImages.${message.id}'),
                                        style: flat,
                                        onPressed: loadingImages
                                            ? null
                                            : () {
                                                setState(() => _images = true);
                                                _setAlways(true);
                                              },
                                        child: Text(l.alwaysShowImages),
                                      ),
                                  ],
                                ),
                              ],
                            ),
                          ),
                          if (loadingImages)
                            const SizedBox.square(
                              dimension: 18,
                              child: CircularProgressIndicator(strokeWidth: 2),
                            ),
                        ],
                      ),
                    ),
                  ),
                ),
              ReadAloudBar(messageId: message.id),
              MessageText(
                id: message.id,
                html: body.html,
                text: body.text,
                highlight: highlight,
                fold: !isForwardSubject(message.subject),
                themed: !own,
                bleed: phone,
                wide: wide,
              ),
              if (files.isNotEmpty) ...[
                const SizedBox(height: 12),
                AttachmentChips(
                  messageId: inside
                      ? '${message.id}.${certified!.part}'
                      : message.id,
                  files: files,
                  scanned: body.virusScan,
                ),
              ],
              const SizedBox(height: 12),
              Wrap(
                spacing: 8,
                children: [
                  if (message.isDraft)
                    FilledButton.icon(
                      key: Key('continueDraft.${message.id}'),
                      onPressed: () =>
                          continueDraft(context, ref, message, body),
                      icon: const Icon(Icons.edit_outlined),
                      label: Text(l.continueDraft),
                    )
                  else ...[
                    HoverSpring(
                      builder: (context, t) => OutlinedButton.icon(
                        key: Key('reply.${message.id}'),
                        onPressed: () => replyToMessage(
                          context,
                          ref,
                          message,
                          all: false,
                          bodyText: body.text,
                        ),
                        icon: MotionIcon(Icons.reply, t: t),
                        label: Text(l.reply),
                      ),
                    ),
                    HoverSpring(
                      builder: (context, t) => OutlinedButton.icon(
                        key: Key('replyAll.${message.id}'),
                        onPressed: () => replyToMessage(
                          context,
                          ref,
                          message,
                          all: true,
                          bodyText: body.text,
                        ),
                        icon: MotionIcon(Icons.reply_all, t: t),
                        label: Text(l.replyAll),
                      ),
                    ),
                    HoverSpring(
                      builder: (context, t) => OutlinedButton.icon(
                        key: Key('forward.${message.id}'),
                        onPressed: () => forwardMessage(
                          context,
                          ref,
                          message,
                          bodyText: body.text,
                        ),
                        icon: MotionIcon(Icons.forward, t: t),
                        label: Text(l.forward),
                      ),
                    ),
                  ],
                  if (dark && body.html != null)
                    IconButton(
                      key: Key('ownColors.${message.id}'),
                      tooltip: own ? l.mailThemeColors : l.mailOwnColors,
                      icon: Icon(
                        own
                            ? Icons.dark_mode_outlined
                            : Icons.light_mode_outlined,
                      ),
                      onPressed: () => setState(() => _ownColors = !own),
                    ),
                  MenuAnchor(
                    menuChildren: [
                      MenuItemButton(
                        key: Key('forwardAttachment.${message.id}'),
                        leadingIcon: const Icon(Icons.attach_email_outlined),
                        onPressed: () => forwardMessage(
                          context,
                          ref,
                          message,
                          asAttachment: true,
                        ),
                        child: Text(l.forwardAsAttachment),
                      ),
                      if (ref.watch(speakerProvider) != null)
                        MenuItemButton(
                          key: Key('readAloud.${message.id}'),
                          leadingIcon: const Icon(Icons.volume_up_outlined),
                          onPressed: () =>
                              readAloud(context, ref, message, body),
                          child: Text(l.readAloud),
                        ),
                      if (ownAddress && !message.isDraft)
                        MenuItemButton(
                          key: Key('sendAgain.${message.id}'),
                          leadingIcon: const Icon(Icons.replay),
                          onPressed: () => sendAgain(context, ref, message.id),
                          child: Text(l.sendAgain),
                        ),
                      if (canPrintMail)
                        MenuItemButton(
                          key: Key('print.${message.id}'),
                          leadingIcon: const Icon(Icons.print_outlined),
                          onPressed: () => printMessage(context, message, body),
                          child: Text(l.printMail),
                        ),
                      MenuItemButton(
                        key: Key('saveOriginal.${message.id}'),
                        leadingIcon: const Icon(Icons.download_outlined),
                        onPressed: () => _saveOriginal(context, message),
                        child: Text(l.saveOriginal),
                      ),
                      MenuItemButton(
                        key: Key('source.${message.id}'),
                        leadingIcon: const Icon(Icons.code),
                        onPressed: () => Navigator.of(context).push(
                          MaterialPageRoute<void>(
                            builder: (_) => SourceScreen(
                              messageId: message.id,
                              onSave: (context) =>
                                  _saveOriginal(context, message),
                            ),
                          ),
                        ),
                        child: Text(l.viewSource),
                      ),
                      if (body.html != null && phone)
                        MenuItemButton(
                          key: Key('wide.${message.id}'),
                          leadingIcon: Icon(
                            wide
                                ? Icons.fit_screen_outlined
                                : Icons.open_in_full,
                          ),
                          onPressed: () => setState(() => _wide = !wide),
                          child: Text(wide ? l.mailFit : l.mailWide),
                        ),
                      if (widget.onSplit case final split?)
                        MenuItemButton(
                          key: Key('split.${message.id}'),
                          leadingIcon: const Icon(splitIcon),
                          onPressed: split,
                          child: Text(l.splitThread),
                        ),
                      if (!ownAddress && message.fromAddr.contains('@'))
                        MenuItemButton(
                          key: Key('addContact.${message.id}'),
                          leadingIcon: const Icon(Icons.person_add_alt),
                          onPressed: () => editContact(
                            context,
                            ref,
                            email: message.fromAddr.trim().toLowerCase(),
                            name: message.fromName,
                          ),
                          child: Text(l.addToContacts),
                        ),
                      if (always && askImages)
                        MenuItemButton(
                          key: Key('stopImages.${message.id}'),
                          leadingIcon: const Icon(
                            Icons.image_not_supported_outlined,
                          ),
                          onPressed: () => _setAlways(false),
                          child: Text(l.stopShowingImages),
                        ),
                      if (!ownAddress && message.fromAddr.contains('@'))
                        inSpam
                            ? MenuItemButton(
                                key: Key('allowSender.${message.id}'),
                                leadingIcon: const Icon(
                                  Icons.check_circle_outline,
                                ),
                                onPressed: () =>
                                    allowSender(context, ref, message.fromAddr),
                                child: Text(l.allowSender),
                              )
                            : MenuItemButton(
                                key: Key('blockSender.${message.id}'),
                                leadingIcon: const Icon(Icons.block),
                                onPressed: () =>
                                    blockSender(context, ref, message.fromAddr),
                                child: Text(l.blockSender),
                              ),
                    ],
                    builder: (context, menu, _) => IconButton(
                      key: Key('messageMore.${message.id}'),
                      tooltip: l.moreMessageActions,
                      icon: const Icon(Icons.more_horiz),
                      onPressed: () => menu.isOpen ? menu.close() : menu.open(),
                    ),
                  ),
                ],
              ),
            ]),
          );
        },
      ),
    );
  }

  static List<Widget> _besides(bool phone, List<Widget> children) => !phone
      ? children
      : [
          for (final c in children)
            c is MessageText
                ? c
                : Padding(
                    padding: const EdgeInsets.symmetric(horizontal: mailSide),
                    child: c,
                  ),
        ];
}
