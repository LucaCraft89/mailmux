import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../l10n/l10n.dart';
import '../compose/compose_screen.dart';
import '../mail/after_action.dart';
import '../mail/look_for_mail.dart';
import '../mail/mail_controllers.dart';
import '../mail/mute.dart';
import '../mail/snooze.dart';
import '../mail/thread_actions.dart';
import '../../core/toast/toast.dart';
import '../theme/theme_settings.dart';

/// Focus node of the search bar, so `/` can jump to it.
final searchFocusProvider = Provider<FocusNode>((ref) {
  final node = FocusNode(debugLabel: 'search');
  ref.onDispose(node.dispose);
  return node;
});

/// Gmail-style single-key shortcuts for the mail screen. Keys are ignored
/// while a text field has focus, with a modifier held, or when another
/// route (composer, settings, a dialog) is on top.
class MailShortcuts extends ConsumerStatefulWidget {
  const MailShortcuts({super.key, required this.twoPane, required this.child});

  /// j/k move the reading pane; only meaningful when it is visible.
  final bool twoPane;
  final Widget child;

  @override
  ConsumerState<MailShortcuts> createState() => _MailShortcutsState();
}

class _MailShortcutsState extends ConsumerState<MailShortcuts> {
  @override
  void initState() {
    super.initState();
    HardwareKeyboard.instance.addHandler(_onKey);
  }

  @override
  void dispose() {
    HardwareKeyboard.instance.removeHandler(_onKey);
    super.dispose();
  }

  bool _typing() {
    final ctx = FocusManager.instance.primaryFocus?.context;
    if (ctx == null) return false;
    return ctx.widget is EditableText ||
        ctx.findAncestorStateOfType<EditableTextState>() != null;
  }

  bool _onKey(KeyEvent e) {
    if (e is! KeyDownEvent || !mounted) return false;
    if (!(ModalRoute.of(context)?.isCurrent ?? true)) return false;
    final kb = HardwareKeyboard.instance;
    if (kb.isControlPressed || kb.isMetaPressed || kb.isAltPressed) {
      return false;
    }
    if (e.logicalKey == LogicalKeyboardKey.escape) return _escape();
    if (_typing()) return false;
    final ch = e.character;
    if (ch == null) return false;
    return switch (ch) {
      'j' => _move(1),
      'k' => _move(-1),
      'x' => _toggleSelect(),
      'e' => _act(ThreadOp.archive),
      '#' => _act(ThreadOp.trash),
      '!' => _act(ThreadOp.spam),
      's' => _star(),
      'b' => _snooze(),
      'm' => _mute(),
      'c' => _do(() => openComposer(context)),
      'u' => _do(
        () => lookForMail(context, ref, ref.read(selectedViewProvider)),
      ),
      '/' => _do(() => ref.read(searchFocusProvider).requestFocus()),
      '?' => _do(() => showShortcutsHelp(context)),
      _ => false,
    };
  }

  bool _do(void Function() f) {
    f();
    return true;
  }

  List<ThreadSummary> get _items =>
      ref.read(threadListProvider(ref.read(selectedViewProvider))).items;

  bool _move(int delta) {
    if (!widget.twoPane) return false;
    final items = _items;
    if (items.isEmpty) return true;
    final current = ref.read(selectedThreadProvider);
    final i = items.indexWhere((t) => t.id == current);
    final next = i < 0 ? 0 : (i + delta).clamp(0, items.length - 1);
    ref.read(selectedThreadProvider.notifier).select(items[next].id);
    return true;
  }

  bool _toggleSelect() {
    final current = ref.read(selectedThreadProvider);
    if (current == null) return false;
    ref.read(threadSelectionProvider.notifier).toggle(current);
    return true;
  }

  /// The ticked threads, else the one in the reading pane.
  List<String> _targets() {
    final picked = ref.read(threadSelectionProvider);
    if (picked.isNotEmpty) {
      return ref.read(threadSelectionProvider.notifier).among(_items);
    }
    final current = ref.read(selectedThreadProvider);
    return current == null ? const [] : [current];
  }

  bool _snooze() {
    final ids = _targets();
    if (ids.isEmpty || !snoozeApplies(ref.read(selectedViewProvider))) {
      return false;
    }
    snoozeWithPicker(context, ref, threadIds: ids);
    return true;
  }

  /// Mutes the targets, or unmutes them when all are muted.
  bool _mute() {
    final ids = _targets();
    if (ids.isEmpty || !snoozeApplies(ref.read(selectedViewProvider))) {
      return false;
    }
    final muted = _items.where((t) => ids.contains(t.id) && t.muted).length;
    runMute(context, ref, threadIds: ids, mute: muted < ids.length);
    return true;
  }

  bool _act(ThreadOp op) {
    final view = ref.read(selectedViewProvider);
    if (!opsForView(view).contains(op)) return false;
    final ids = _targets();
    if (ids.isEmpty) return false;
    // Keep reading: open the one after the last one acted on, or before.
    final after = neighbourOf(
      _items,
      ids.toSet(),
      ref.read(afterActionProvider) == AfterAction.previous
          ? AfterAction.previous
          : AfterAction.next,
    );
    final hadPane = ref.read(selectedThreadProvider) != null;
    runThreadAction(context, ref, threadIds: ids, op: op);
    if (widget.twoPane && hadPane && after != null) {
      ref.read(selectedThreadProvider.notifier).select(after.id);
    }
    return true;
  }

  bool _star() {
    final current = ref.read(selectedThreadProvider);
    final t = _items.where((t) => t.id == current).firstOrNull;
    if (t == null) return false;
    final view = ref.read(selectedViewProvider);
    final toasts = context.toasts;
    final l = context.l10n;
    ref
        .read(threadListProvider(view).notifier)
        .toggleStar(t)
        .then(
          (_) => ref.invalidate(threadMessagesProvider(t.id)),
          onError: (Object e) => toasts.error(describeError(l, e)),
        );
    return true;
  }

  bool _escape() {
    if (!(ModalRoute.of(context)?.isCurrent ?? true)) return false;
    if (_typing()) {
      FocusManager.instance.primaryFocus?.unfocus();
      return true;
    }
    if (ref.read(threadSelectionProvider).isNotEmpty) {
      ref.read(threadSelectionProvider.notifier).clear();
      return true;
    }
    if (ref.read(selectedThreadProvider) != null) {
      ref.read(selectedThreadProvider.notifier).select(null);
      return true;
    }
    return false;
  }

  @override
  Widget build(BuildContext context) => widget.child;
}

Future<void> showShortcutsHelp(BuildContext context) {
  final l = context.l10n;
  final rows = [
    ('j / k', l.shortcutNextPrev),
    ('x', l.shortcutSelect),
    ('e', l.actionArchive),
    ('#', l.actionTrash),
    ('!', l.actionSpam),
    ('s', l.star),
    ('b', l.actionSnooze),
    ('m', l.actionMute),
    ('c', l.compose),
    ('u', l.lookForMail),
    ('/', l.shortcutSearch),
    (
      defaultTargetPlatform == TargetPlatform.macOS ? '⌘ F' : 'Ctrl F',
      l.findInThread,
    ),
    ('Esc', l.shortcutEscape),
    ('?', l.keyboardShortcuts),
  ];
  return showDialog<void>(
    context: context,
    builder: (ctx) => AlertDialog(
      scrollable: true,
      title: Text(l.keyboardShortcuts),
      content: SizedBox(
        width: 360,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            for (final (key, what) in rows)
              Padding(
                padding: const EdgeInsets.symmetric(vertical: 4),
                child: Row(
                  children: [
                    SizedBox(
                      width: 72,
                      child: Text(
                        key,
                        style: Theme.of(ctx).textTheme.labelLarge
                            ?.merge(CodeFont.of(ctx)),
                      ),
                    ),
                    Expanded(child: Text(what)),
                  ],
                ),
              ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(ctx).pop(),
          child: Text(l.close),
        ),
      ],
    ),
  );
}
