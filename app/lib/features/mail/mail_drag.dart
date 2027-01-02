import 'package:flutter/gestures.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../theme/theme_settings.dart';
import 'mail_controllers.dart';
import 'mail_view.dart';
import 'snooze.dart';
import 'tabs.dart';
import 'thread_actions.dart';

/// Conversations on their way from a list to a folder, label or tab.
class DraggedMail {
  const DraggedMail({
    required this.ids,
    required this.accountIds,
    required this.view,
  });
  final List<String> ids;

  /// Empty: not known for all of them.
  final Set<String> accountIds;
  final MailView view;
}

/// Where mail can be dropped.
sealed class MailDrop {
  const MailDrop();
}

class FolderDrop extends MailDrop {
  const FolderDrop(this.folder);
  final Folder folder;
}

class MailboxDrop extends MailDrop {
  const MailboxDrop(this.box);
  final Mailbox box;
}

class LabelDrop extends MailDrop {
  const LabelDrop(this.label);
  final MailLabel label;
}

class TabDrop extends MailDrop {
  const TabDrop(this.tab, this.name);
  final String tab;
  final String name;
}

ThreadOp? _opOf(Folder f) => switch (f) {
  Folder.inbox => ThreadOp.inbox,
  Folder.archive => ThreadOp.archive,
  Folder.trash => ThreadOp.trash,
  Folder.spam => ThreadOp.spam,
  _ => null,
};

/// The inbox or archive beside the folder that [view] shows.
Mailbox? _beside(ProviderContainer c, MailView view, Folder f) {
  if (!view.isMailbox || f != Folder.inbox && f != Folder.archive) return null;
  final boxes = c.read(mailboxesProvider).value ?? const <Mailbox>[];
  final from = boxes.where((m) => m.id == view.mailboxId).firstOrNull;
  return boxes
      .where((m) => m.accountId == from?.accountId && m.role == f.name)
      .firstOrNull;
}

/// Something happens when [mail] is dropped on [on].
bool canDropMail(ProviderContainer c, DraggedMail mail, MailDrop on) {
  final v = mail.view;
  return switch (on) {
    FolderDrop(folder: Folder.starred) => v.folder != Folder.starred,
    FolderDrop(folder: Folder.snoozed) =>
      v.folder != Folder.snoozed && snoozeApplies(v),
    FolderDrop(:final folder) =>
      v.folder != folder &&
          (opsForView(v).contains(_opOf(folder)) ||
              _beside(c, v, folder) != null),
    MailboxDrop(:final box) =>
      box.id != v.mailboxId &&
          (mail.accountIds.isEmpty || mail.accountIds.contains(box.accountId)),
    LabelDrop(:final label) => label.id != v.labelId,
    TabDrop(:final tab) =>
      v.folder == Folder.inbox &&
          !v.isSearch &&
          tab != (v.category ?? 'primary') &&
          c.read(canMoveToTabProvider),
  };
}

Future<void> dropMail(
  BuildContext context,
  WidgetRef ref,
  DraggedMail mail,
  MailDrop on,
) async {
  final ids = mail.ids;
  final c = ProviderScope.containerOf(context, listen: false);
  switch (on) {
    case FolderDrop(folder: Folder.starred):
      await runFlags(context, ref, threadIds: ids, flagged: true);
    case FolderDrop(folder: Folder.snoozed):
      await snoozeWithPicker(context, ref, threadIds: ids);
    case FolderDrop(:final folder):
      final op = _opOf(folder)!;
      final plain = opsForView(mail.view).contains(op);
      await runThreadAction(
        context,
        ref,
        threadIds: ids,
        op: plain ? op : ThreadOp.move,
        target: plain ? null : _beside(c, mail.view, folder),
      );
    case MailboxDrop(:final box):
      await runThreadAction(
        context,
        ref,
        threadIds: ids,
        op: ThreadOp.move,
        target: box,
      );
    case LabelDrop(:final label):
      await _addLabel(context, c, ids, label);
    case TabDrop(:final tab, :final name):
      await moveToTab(context, ref, threadIds: ids, to: (tab: tab, name: name));
  }
}

Future<void> _addLabel(
  BuildContext context,
  ProviderContainer c,
  List<String> ids,
  MailLabel label,
) async {
  final l = context.l10n;
  final toasts = context.toasts;
  if (!await confirmMany(context, ids.length, l.actionLabel)) return;
  final view = c.read(selectedViewProvider);
  final list = c.read(threadListProvider(view).notifier);
  final api = c.read(apiProvider);
  // Undo leaves the label on those that had it.
  final had = {
    for (final t in c.read(threadListProvider(view)).items)
      if (t.labels.contains(label.id)) t.id,
  };
  final added = [
    for (final id in ids)
      if (!had.contains(id)) id,
  ];
  const key = Key('thread.action');
  Future<void> set({required bool add}) async {
    list.setLabelLocally(added.toSet(), label.id, add: add);
    try {
      await api.applyLabel(added, label.id, add: add);
      toasts.show(
        add ? l.threadsLabeled(added.length, label.name) : l.undone,
        key: key,
        icon: add ? Icons.label_outline : Icons.undo,
        action: add
            ? ToastAction(
                l.undo,
                key: const Key('thread.undo'),
                () => set(add: false),
              )
            : null,
      );
    } on ApiException catch (e) {
      toasts.error(describeError(l, e), key: key);
      await list.refresh();
    }
  }

  c.read(threadSelectionProvider.notifier).clear();
  if (added.isEmpty) {
    toasts.show(l.actionNothingChanged, key: key);
    return;
  }
  await set(add: true);
}

/// Lets a mouse pick up [child]. Fingers and pens swipe and scroll as usual.
class MailDraggable extends StatelessWidget {
  const MailDraggable({
    super.key,
    required this.mail,
    required this.title,
    required this.child,
  });

  /// Asked for when the drag begins.
  final DraggedMail Function() mail;

  /// The subject, shown while this conversation is dragged alone.
  final String title;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    DraggedMail? once;
    DraggedMail dragged() => once ??= mail();
    return _MouseDraggable(
      data: dragged,
      maxSimultaneousDrags: 1,
      dragAnchorStrategy: pointerDragAnchorStrategy,
      feedback: Builder(
        builder: (_) {
          final t = Theme.of(context);
          final n = dragged().ids.length;
          return Transform.translate(
            // Beside the pointer, which stays free to aim.
            offset: const Offset(12, 8),
            child: Material(
              key: const Key('mail.dragged'),
              elevation: 6,
              color: t.colorScheme.secondaryContainer,
              borderRadius: Corners.of(context, 12),
              child: Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: 12,
                  vertical: 8,
                ),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Icon(
                      Icons.mail_outline,
                      size: 20,
                      color: t.colorScheme.onSecondaryContainer,
                    ),
                    const SizedBox(width: 8),
                    ConstrainedBox(
                      constraints: const BoxConstraints(maxWidth: 220),
                      child: Text(
                        n > 1 ? context.l10n.selectedCount(n) : title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: t.textTheme.labelLarge?.copyWith(
                          color: t.colorScheme.onSecondaryContainer,
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          );
        },
      ),
      child: child,
    );
  }
}

class _MouseDraggable extends Draggable<DraggedMail Function()> {
  const _MouseDraggable({
    required super.child,
    required super.feedback,
    super.data,
    super.maxSimultaneousDrags,
    super.dragAnchorStrategy,
  });

  @override
  MultiDragGestureRecognizer createRecognizer(
    GestureMultiDragStartCallback onStart,
  ) => _MouseDrag()..onStart = onStart;
}

class _MouseDrag extends MultiDragGestureRecognizer {
  _MouseDrag()
    : super(
        debugOwner: null,
        supportedDevices: const {PointerDeviceKind.mouse},
        allowedButtonsFilter: (b) => b == kPrimaryButton,
      );

  @override
  MultiDragPointerState createNewPointerState(PointerDownEvent event) =>
      _MouseDragState(event.position, event.kind, gestureSettings);

  @override
  String get debugDescription => 'mail drag';
}

class _MouseDragState extends MultiDragPointerState {
  _MouseDragState(super.initialPosition, super.kind, super.gestureSettings);

  /// A hand is not still while it clicks.
  static const _slop = 8.0;

  @override
  void checkForResolutionAfterMove() {
    if (pendingDelta!.distance > _slop) {
      resolve(GestureDisposition.accepted);
    }
  }

  @override
  void accepted(GestureMultiDragStartCallback starter) =>
      starter(initialPosition);
}

/// Takes mail that is dropped on [child], and shows that it would.
class MailDropTarget extends ConsumerWidget {
  const MailDropTarget({
    super.key,
    required this.on,
    required this.child,
    this.radius = 28,
    this.inset = 0,
  });
  final MailDrop on;
  final Widget child;
  final double radius;

  /// Room left and right of what the child paints.
  final double inset;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final color = Theme.of(context).colorScheme.primary;
    return DragTarget<DraggedMail Function()>(
      onWillAcceptWithDetails: (d) => canDropMail(
        ProviderScope.containerOf(context, listen: false),
        d.data(),
        on,
      ),
      onAcceptWithDetails: (d) => dropMail(context, ref, d.data(), on),
      builder: (context, over, _) => Stack(
        fit: StackFit.passthrough,
        children: [
          child,
          if (over.isNotEmpty)
            Positioned.fill(
              left: inset,
              right: inset,
              child: IgnorePointer(
                child: DecoratedBox(
                  decoration: BoxDecoration(
                    borderRadius: Corners.of(context, radius),
                    color: color.withValues(alpha: 0.12),
                    border: Border.all(color: color, width: 2),
                  ),
                ),
              ),
            ),
        ],
      ),
    );
  }
}

/// A drawer entry that mail can be dropped on.
class DropDestination extends NavigationDrawerDestination {
  const DropDestination({
    super.key,
    required this.on,
    required super.icon,
    super.selectedIcon,
    required super.label,
  });
  final MailDrop on;

  @override
  Widget build(BuildContext context) =>
      MailDropTarget(on: on, inset: 12, child: super.build(context));
}

/// The narrow navigation as a place to drop mail. Its icons are small: what
/// counts is the nearest one.
class RailDropArea extends ConsumerStatefulWidget {
  const RailDropArea({super.key, required this.folders, required this.builder});
  final List<Folder> folders;

  /// Gets a function to pass each folder's icon through.
  final Widget Function(Widget Function(Folder, Widget) icon) builder;

  @override
  ConsumerState<RailDropArea> createState() => _RailDropAreaState();
}

class _RailDropAreaState extends ConsumerState<RailDropArea> {
  final _keys = <Folder, GlobalKey>{};
  Folder? _over;

  Folder? _at(Offset pointer, DraggedMail mail) {
    Folder? best;
    var far = 36.0;
    for (final MapEntry(key: f, :value) in _keys.entries) {
      final box = value.currentContext?.findRenderObject() as RenderBox?;
      if (box == null || !box.attached || !widget.folders.contains(f)) continue;
      // The middle of icon and name.
      final y = box.localToGlobal(box.size.center(Offset.zero)).dy + 10;
      final d = (pointer.dy - y).abs();
      if (d < far) (best, far) = (f, d);
    }
    final c = ProviderScope.containerOf(context, listen: false);
    return best != null && canDropMail(c, mail, FolderDrop(best)) ? best : null;
  }

  void _show(Folder? f) {
    if (f != _over) setState(() => _over = f);
  }

  Widget _icon(Folder f, Widget icon) {
    final color = Theme.of(context).colorScheme.primary;
    return DecoratedBox(
      key: _keys.putIfAbsent(f, GlobalKey.new),
      decoration: f == _over
          ? BoxDecoration(
              shape: BoxShape.circle,
              boxShadow: [BoxShadow(color: color, spreadRadius: 6)],
            )
          : const BoxDecoration(),
      child: f == _over
          ? IconTheme.merge(
              data: IconThemeData(
                color: Theme.of(context).colorScheme.onPrimary,
              ),
              child: icon,
            )
          : icon,
    );
  }

  @override
  Widget build(BuildContext context) => DragTarget<DraggedMail Function()>(
    onWillAcceptWithDetails: (_) => true,
    onMove: (d) => _show(_at(d.offset, d.data())),
    onLeave: (_) => _show(null),
    onAcceptWithDetails: (d) {
      final f = _at(d.offset, d.data());
      _show(null);
      if (f != null) dropMail(context, ref, d.data(), FolderDrop(f));
    },
    builder: (_, _, _) => widget.builder(_icon),
  );
}
