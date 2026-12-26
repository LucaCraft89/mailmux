import 'package:flutter/gestures.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/haptics.dart';
import '../../core/motion/motion.dart';
import 'inbox_tabs.dart';
import 'mail_actions.dart';
import 'mail_controllers.dart';
import 'mail_view.dart';
import 'tabs.dart';

/// Which way a swipe over the list changes the tab: where no action is set
/// for it.
typedef FreeSwipes = ({bool right, bool left});

const _noSwipes = (right: false, left: false);

/// The tab a swipe from [current] leads to. With both directions free they go
/// one back (right) and one on (left) and stop at the ends. With only one, it
/// goes on, and from the last to the first, so that every tab is in reach.
String? swipedTab(
  List<String> tabs,
  String current,
  FreeSwipes free, {
  required bool right,
}) {
  final at = tabs.indexOf(current);
  if (at < 0 || tabs.length < 2 || !(right ? free.right : free.left)) {
    return null;
  }
  if (free.right != free.left) return tabs[(at + 1) % tabs.length];
  final to = at + (right ? -1 : 1);
  return to < 0 || to >= tabs.length ? null : tabs[to];
}

/// Around the list of the inbox: swipes that have no action of their own
/// change the tab. Rows that take swipes for an action need a
/// [TabSwipeHandle] in them for the other direction.
class TabSwipeArea extends ConsumerStatefulWidget {
  const TabSwipeArea({super.key, required this.view, required this.child});
  final MailView view;
  final Widget child;

  @override
  ConsumerState<TabSwipeArea> createState() => _TabSwipeAreaState();
}

class _TabSwipeAreaState extends ConsumerState<TabSwipeArea>
    with SingleTickerProviderStateMixin {
  static const _enough = 72.0;
  static const _fast = 600.0;

  /// Where the list is, in pixels; springs back to 0.
  late final _at = AnimationController.unbounded(vsync: this);
  var _moved = 0.0;
  FreeSwipes _free = _noSwipes;

  @override
  void dispose() {
    _at.dispose();
    super.dispose();
  }

  String? _target({required bool right}) => swipedTab(
    tabOrder(ref.read(tabsProvider).value?.tabs ?? const []),
    widget.view.category ?? inboxCategories.first,
    _free,
    right: right,
  );

  void _update(DragUpdateDetails d) {
    final before = _moved;
    _moved += d.delta.dx;
    final target = _target(right: _moved > 0);
    if (target != null &&
        (before.abs() >= _enough) != (_moved.abs() >= _enough)) {
      Haptics.tick(ref);
    }
    if (reduceMotion(context)) return;
    // Heavier where it leads nowhere.
    _at.value = _moved * (target == null ? 0.1 : 0.5);
  }

  void _end(DragEndDetails d) {
    final v = d.primaryVelocity ?? 0;
    final right = _moved > 0;
    final flung = v.abs() > _fast && (v > 0) == right;
    final target = _moved.abs() >= _enough || flung
        ? _target(right: right)
        : null;
    _moved = 0;
    if (target == null) return _back();
    ref
        .read(selectedViewProvider.notifier)
        .select(
          widget.view.withCategory(
            target == inboxCategories.first ? null : target,
          ),
        );
    // This list fades away where it is; if it stays after all, it returns.
    _back();
  }

  void _back() {
    _moved = 0;
    _at.animateTo(0, duration: Durations.medium2, curve: Curves.easeOutCubic);
  }

  @override
  Widget build(BuildContext context) {
    final v = widget.view;
    final swipes = ref.watch(swipeActionsProvider);
    final on =
        v.folder == Folder.inbox &&
        !v.isSearch &&
        ref.watch(inboxTabsProvider) &&
        ref.watch(threadSelectionProvider.select((s) => s.isEmpty));
    _free = on
        ? (
            right: !actionApplies(swipes.start, v),
            left: !actionApplies(swipes.end, v),
          )
        : _noSwipes;
    return _Scope(
      state: this,
      free: _free,
      child: _detector(
        _free,
        this,
        ClipRect(
          child: AnimatedBuilder(
            animation: _at,
            builder: (_, child) =>
                Transform.translate(offset: Offset(_at.value, 0), child: child),
            child: widget.child,
          ),
        ),
      ),
    );
  }
}

/// In a row whose swipe has an action in one direction: takes the other. The
/// row itself would take both and do nothing with one.
class TabSwipeHandle extends StatelessWidget {
  const TabSwipeHandle({super.key, required this.child});
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final s = context.dependOnInheritedWidgetOfExactType<_Scope>();
    return s == null ? child : _detector(s.free, s.state, child);
  }
}

class _Scope extends InheritedWidget {
  const _Scope({required this.state, required this.free, required super.child});
  final _TabSwipeAreaState state;
  final FreeSwipes free;

  @override
  bool updateShouldNotify(_Scope old) => old.free != free;
}

Widget _detector(FreeSwipes free, _TabSwipeAreaState to, Widget child) =>
    RawGestureDetector(
      gestures: {
        if (free != _noSwipes)
          _FreeDrag: GestureRecognizerFactoryWithHandlers<_FreeDrag>(
            _FreeDrag.new,
            (r) => r
              ..free = free
              ..gestureSettings = MediaQuery.maybeGestureSettingsOf(to.context)
              ..onUpdate = to._update
              ..onEnd = to._end
              ..onCancel = to._back,
          ),
      },
      child: child,
    );

/// A sideways drag that only starts in a free direction. Fingers and pens: a
/// mouse has the tabs.
class _FreeDrag extends HorizontalDragGestureRecognizer {
  _FreeDrag()
    : super(
        supportedDevices: const {
          PointerDeviceKind.touch,
          PointerDeviceKind.stylus,
        },
      );

  FreeSwipes free = _noSwipes;

  @override
  bool hasSufficientGlobalDistanceToAccept(
    PointerDeviceKind pointerDeviceKind,
    double? deviceTouchSlop,
  ) =>
      (globalDistanceMoved > 0 ? free.right : free.left) &&
      super.hasSufficientGlobalDistanceToAccept(
        pointerDeviceKind,
        deviceTouchSlop,
      );
}
