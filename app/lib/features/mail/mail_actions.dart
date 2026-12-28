import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/prefs/ui_prefs.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import 'mail_controllers.dart';
import 'mail_view.dart';
import 'mute.dart';
import 'snooze.dart';
import 'tabs.dart';
import 'thread_actions.dart';
import 'labels.dart';

/// What a swipe, a hover button or a toolbar button can do to a
/// conversation. Stored by [id] in the synced preferences.
enum MailAction {
  /// Swipes only: the folder's main action (archive in the inbox, restore
  /// in Trash, ...).
  auto('auto'),
  archive('archive'),
  trash('trash'),
  spam('spam'),
  move('move'),
  label('label'),
  tab('tab'),
  snooze('snooze'),
  mute('mute'),
  toggleRead('toggle_read'),
  star('star'),

  /// Toolbar only: act on the newest message.
  reply('reply'),
  replyAll('reply_all'),
  forward('forward'),
  forwardAttachment('forward_attachment'),
  none('none');

  /// Opens the composer rather than changing the conversation.
  bool get composes => const {
    MailAction.reply,
    MailAction.replyAll,
    MailAction.forward,
    MailAction.forwardAttachment,
  }.contains(this);

  const MailAction(this.id);
  final String id;

  static MailAction? parse(Object? v) {
    for (final a in values) {
      if (a.id == v) return a;
    }
    return null;
  }
}

/// Actions a user can place on the toolbar.
const placeableActions = [
  MailAction.archive,
  MailAction.trash,
  MailAction.spam,
  MailAction.move,
  MailAction.label,
  MailAction.tab,
  MailAction.snooze,
  MailAction.mute,
  MailAction.toggleRead,
  MailAction.star,
  MailAction.reply,
  MailAction.replyAll,
  MailAction.forward,
  MailAction.forwardAttachment,
];

/// Actions a swipe can do.
const swipeActions = [
  MailAction.auto,
  MailAction.archive,
  MailAction.trash,
  MailAction.toggleRead,
  MailAction.star,
  MailAction.spam,
  MailAction.move,
  MailAction.snooze,
  MailAction.mute,
  MailAction.none,
];

const defaultHoverActions = [
  MailAction.archive,
  MailAction.trash,
  MailAction.toggleRead,
  MailAction.snooze,
];
const defaultToolbarActions = [
  MailAction.archive,
  MailAction.trash,
  MailAction.spam,
  MailAction.move,
  MailAction.label,
  MailAction.snooze,
  MailAction.toggleRead,
  MailAction.star,
];
const maxHoverActions = 4;

/// Actions a user can place on rows (the star is always there).
final hoverableActions = [
  for (final a in placeableActions)
    if (a != MailAction.star && !a.composes) a,
];

List<MailAction> _list(Object? v, List<MailAction> fallback) {
  if (v is! List) return fallback;
  final out = <MailAction>[];
  for (final e in v) {
    final a = MailAction.parse(e);
    if (a != null && placeableActions.contains(a) && !out.contains(a)) {
      out.add(a);
    }
  }
  return out;
}

/// Swipe right (start to end) and swipe left (end to start).
final swipeActionsProvider = Provider<({MailAction start, MailAction end})>((
  ref,
) {
  MailAction read(String k) =>
      MailAction.parse(
        ref.watch(uiPrefsProvider.select((p) => p.at(['actions', k]))),
      ) ??
      MailAction.auto;
  return (start: read('swipe_start'), end: read('swipe_end'));
});

/// Buttons that replace the date when the pointer is over a row.
final hoverActionsProvider = Provider<List<MailAction>>(
  (ref) => _list(
    ref.watch(uiPrefsProvider.select((p) => p.at(['actions', 'hover']))),
    defaultHoverActions,
  ).where(hoverableActions.contains).take(maxHoverActions).toList(),
);

/// Buttons of the conversation toolbar, in order; the rest go to its menu.
final toolbarActionsProvider = Provider<List<MailAction>>(
  (ref) => _list(
    ref.watch(uiPrefsProvider.select((p) => p.at(['actions', 'toolbar']))),
    defaultToolbarActions,
  ),
);

void setActionPref(WidgetRef ref, String key, Object? value) =>
    ref.read(uiPrefsProvider.notifier).set(['actions', key], value);

/// What [a] does in [view], or null where it does not apply. Archive in
/// Archive or Trash restores to the inbox; Spam in Spam means "not spam".
ThreadOp? opFor(MailAction a, MailView view) {
  final ops = opsForView(view);
  return switch (a) {
    MailAction.auto => ops.isEmpty ? null : ops.first,
    MailAction.archive =>
      ops.contains(ThreadOp.archive)
          ? ThreadOp.archive
          : view.folder == Folder.spam
          ? null
          : ops.contains(ThreadOp.inbox)
          ? ThreadOp.inbox
          : null,
    MailAction.trash => ops.contains(ThreadOp.trash) ? ThreadOp.trash : null,
    MailAction.spam =>
      ops.contains(ThreadOp.spam)
          ? ThreadOp.spam
          : view.folder == Folder.spam
          ? ThreadOp.inbox
          : null,
    MailAction.move => ThreadOp.move,
    _ => null,
  };
}

/// [a] can be used in [view].
bool actionApplies(MailAction a, MailView view) => switch (a) {
  MailAction.toggleRead || MailAction.star || MailAction.label => true,
  MailAction.snooze || MailAction.mute => snoozeApplies(view),
  MailAction.tab => view.folder == Folder.inbox && !view.isSearch,
  _ when a.composes => true,
  MailAction.none => false,
  _ => opFor(a, view) != null,
};

IconData actionIcon(
  MailAction a,
  MailView view, {
  bool unread = false,
  bool starred = false,
  bool muted = false,
}) => switch (a) {
  MailAction.mute => muteIcon(!muted),
  MailAction.toggleRead =>
    unread ? Icons.mark_email_read_outlined : Icons.mark_email_unread_outlined,
  MailAction.star => starred ? Icons.star : Icons.star_border,
  MailAction.snooze => Icons.snooze,
  MailAction.label => Icons.label_outline,
  MailAction.tab => Icons.tab,
  _ when a.composes => actionSettingsIcon(a),
  MailAction.none => Icons.block,
  MailAction.auto => switch (opFor(a, view)) {
    final op? => opIcon(op, view),
    null => Icons.swipe,
  },
  _ => opIcon(opFor(a, view) ?? _plainOp(a), view),
};

String actionLabel(
  AppLocalizations l,
  MailAction a,
  MailView view, {
  bool unread = false,
  bool starred = false,
  bool muted = false,
}) => switch (a) {
  MailAction.mute => muted ? l.actionUnmute : l.actionMute,
  MailAction.toggleRead => unread ? l.actionMarkRead : l.actionMarkUnread,
  MailAction.star => starred ? l.unstar : l.star,
  MailAction.snooze => l.actionSnooze,
  MailAction.label => l.actionLabel,
  MailAction.tab => l.actionMoveToTab,
  _ when a.composes => actionName(l, a),
  MailAction.none => l.actionNone,
  MailAction.auto => l.actionAuto,
  _ => opLabel(l, opFor(a, view) ?? _plainOp(a), view),
};

/// Name of [a] in settings, where no folder applies.
String actionName(AppLocalizations l, MailAction a) => switch (a) {
  MailAction.toggleRead => l.actionReadUnread,
  MailAction.mute => l.actionMute,
  MailAction.label => l.actionLabel,
  MailAction.tab => l.actionMoveToTab,
  MailAction.star => l.star,
  MailAction.snooze => l.actionSnooze,
  MailAction.reply => l.reply,
  MailAction.replyAll => l.replyAll,
  MailAction.forward => l.forward,
  MailAction.forwardAttachment => l.forwardAsAttachment,
  MailAction.none => l.actionNone,
  MailAction.auto => l.actionAuto,
  _ => opLabel(l, _plainOp(a), MailView.unifiedInbox),
};

IconData actionSettingsIcon(MailAction a) => switch (a) {
  MailAction.toggleRead => Icons.mark_email_unread_outlined,
  MailAction.label => Icons.label_outline,
  MailAction.tab => Icons.tab,
  MailAction.star => Icons.star_border,
  MailAction.snooze => Icons.snooze,
  MailAction.mute => muteIcon(true),
  MailAction.reply => Icons.reply,
  MailAction.replyAll => Icons.reply_all,
  MailAction.forward => Icons.forward,
  MailAction.forwardAttachment => Icons.attach_email_outlined,
  MailAction.none => Icons.block,
  MailAction.auto => Icons.auto_awesome_outlined,
  _ => opIcon(_plainOp(a), MailView.unifiedInbox),
};

ThreadOp _plainOp(MailAction a) => switch (a) {
  MailAction.trash => ThreadOp.trash,
  MailAction.spam => ThreadOp.spam,
  MailAction.move => ThreadOp.move,
  _ => ThreadOp.archive,
};

/// Swipe colours: destructive actions red, the rest in the theme's tones.
(Color, Color) actionColors(
  ColorScheme cs,
  MailAction a,
  MailView view,
) => switch (opFor(a, view)) {
  ThreadOp.trash || ThreadOp.spam => (cs.errorContainer, cs.onErrorContainer),
  _ when a == MailAction.star => (cs.tertiaryContainer, cs.onTertiaryContainer),
  _ when a == MailAction.toggleRead => (
    cs.secondaryContainer,
    cs.onSecondaryContainer,
  ),
  _ => (cs.primaryContainer, cs.onPrimaryContainer),
};

/// Runs [a] on [thread] from the list (swipe or hover). Returns whether the
/// thread leaves the list.
Future<bool> runRowAction(
  BuildContext context,
  WidgetRef ref,
  MailAction a,
  ThreadSummary thread,
  MailView view, {
  Mailbox? target,
  DateTime? snoozeAt,
}) async {
  final l = context.l10n;
  final toasts = context.toasts;
  final list = ref.read(threadListProvider(view).notifier);
  switch (a) {
    case MailAction.toggleRead:
      try {
        await list.toggleRead(thread);
      } on ApiException catch (e) {
        toasts.error(describeError(l, e));
      }
      return false;
    case MailAction.star:
      try {
        await list.toggleStar(thread);
      } on ApiException catch (e) {
        toasts.error(describeError(l, e));
      }
      return false;
    case MailAction.label:
      await pickLabels(
        context,
        ref,
        threadIds: [thread.id],
        current: {thread.id: thread.labels},
      );
      return false;
    case MailAction.tab:
      return moveToTab(context, ref, threadIds: [thread.id]);
    case MailAction.snooze:
      final at = snoozeAt ?? await pickSnoozeTime(context);
      if (at == null || !context.mounted) return false;
      await runSnooze(context, ref, threadIds: [thread.id], until: at);
      return view.folder == Folder.inbox;
    case MailAction.mute:
      await runMute(context, ref, threadIds: [thread.id], mute: !thread.muted);
      return view.folder == Folder.inbox && !thread.muted;
    case MailAction.move:
      final t =
          target ??
          await pickMoveTarget(context, accountIds: {...thread.accountIds});
      if (t == null || !context.mounted) return false;
      await runThreadAction(
        context,
        ref,
        threadIds: [thread.id],
        op: ThreadOp.move,
        target: t,
      );
      return true;
    default:
      final op = opFor(a, view);
      if (op == null) return false;
      await runThreadAction(context, ref, threadIds: [thread.id], op: op);
      return true;
  }
}

/// Marks the open conversation unread and goes back to the list, as the
/// reading pane would mark it read again.
Future<void> markThreadUnread(
  BuildContext context,
  WidgetRef ref,
  String threadId,
) async {
  final l = context.l10n;
  final toasts = context.toasts;
  final container = ProviderScope.containerOf(context, listen: false);
  final view = container.read(selectedViewProvider);
  container.read(selectedThreadProvider.notifier).select(null);
  container.read(threadListProvider(view).notifier).setUnreadLocally(threadId);
  try {
    await container.read(apiProvider).setThreadFlags(threadId, seen: false);
  } on ApiException catch (e) {
    toasts.error(describeError(l, e));
  }
}

// ---- Navigation ----

/// Order and visibility of the drawer's folders and labels. Hidden entries
/// are keyed `folder:<name>` or `label:<mailbox id>`.
@immutable
class NavPrefs {
  const NavPrefs({
    this.folders = Folder.values,
    this.labels = const [],
    this.hidden = const {},
  });
  final List<Folder> folders;

  /// Mailbox ids in the user's order; labels not listed follow, sorted.
  final List<String> labels;
  final Set<String> hidden;

  static String folderKey(Folder f) => 'folder:${f.name}';
  static String labelKey(String id) => 'label:$id';

  bool folderHidden(Folder f) => hidden.contains(folderKey(f));
  bool labelHidden(String id) => hidden.contains(labelKey(id));

  /// [boxes] in the user's order; ones never placed keep their given order
  /// after the placed ones.
  List<Mailbox> orderLabels(List<Mailbox> boxes) {
    final rank = {for (var i = 0; i < labels.length; i++) labels[i]: i};
    final given = {for (var i = 0; i < boxes.length; i++) boxes[i].id: i};
    return [...boxes]..sort((a, b) {
      final ra = rank[a.id], rb = rank[b.id];
      if (ra != null && rb != null) return ra.compareTo(rb);
      if (ra != null) return -1;
      if (rb != null) return 1;
      return given[a.id]!.compareTo(given[b.id]!);
    });
  }
}

final navPrefsProvider = Provider<NavPrefs>((ref) {
  final raw = ref.watch(uiPrefsProvider.select((p) => p.at(['nav'])));
  if (raw is! Map) return const NavPrefs();
  final folders = <Folder>[];
  if (raw['folders'] case final List<Object?> list) {
    for (final n in list) {
      for (final f in Folder.values) {
        if (f.name == n && !folders.contains(f)) folders.add(f);
      }
    }
  }
  // Folders added in later versions go after the one they follow by default.
  for (final (i, f) in Folder.values.indexed) {
    if (folders.contains(f)) continue;
    final before = i == 0 ? -1 : folders.indexOf(Folder.values[i - 1]);
    folders.insert(before + 1, f);
  }
  return NavPrefs(
    folders: folders,
    labels: [
      if (raw['labels'] case final List<Object?> list)
        for (final e in list)
          if (e is String) e,
    ],
    hidden: {
      if (raw['hidden'] case final List<Object?> list)
        for (final e in list)
          if (e is String) e,
    },
  );
});

void setNavPref(WidgetRef ref, String key, Object? value) =>
    ref.read(uiPrefsProvider.notifier).set(['nav', key], value);
