import 'dart:async';

import 'package:flutter/physics.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_color_utilities/material_color_utilities.dart';
import 'package:material_ui/material_ui.dart';

import '../motion/motion.dart';
import '../../l10n/l10n.dart';
import 'toast.dart';
import '../../features/theme/theme_settings.dart';

const _amber = 0xFFFFB300;
const _green = 0xFF2E7D32;
const _gap = 8.0;
const _peek = 10.0;

/// Container, content and accent colours for [tone] in [theme]: amber and
/// green are pulled toward the theme's primary so they sit in its palette.
({Color bg, Color fg, Color accent}) toastColors(
  ThemeData theme,
  ToastTone tone,
) {
  final cs = theme.colorScheme;
  ({Color bg, Color fg, Color accent}) seeded(int seed) {
    final s = ColorScheme.fromSeed(
      seedColor: Color(Blend.harmonize(seed, cs.primary.toARGB32())),
      brightness: theme.brightness,
    );
    return (
      bg: s.primaryContainer,
      fg: s.onPrimaryContainer,
      accent: s.primary,
    );
  }

  return switch (tone) {
    ToastTone.neutral => (
      bg: cs.inverseSurface,
      fg: cs.onInverseSurface,
      accent: cs.inversePrimary,
    ),
    ToastTone.progress => seeded(_amber),
    ToastTone.success => seeded(_green),
    ToastTone.error => (
      bg: cs.errorContainer,
      fg: cs.onErrorContainer,
      accent: cs.error,
    ),
  };
}

/// How many [KeepBarFree] are on screen.
final _barsInUse = ValueNotifier(0);

/// Around a page whose top bar people go on using while messages show:
/// they then come below it.
class KeepBarFree extends StatefulWidget {
  const KeepBarFree({super.key, required this.child});
  final Widget child;

  @override
  State<KeepBarFree> createState() => _KeepBarFreeState();
}

class _KeepBarFreeState extends State<KeepBarFree> {
  @override
  void initState() {
    super.initState();
    scheduleMicrotask(() => _barsInUse.value++);
  }

  @override
  void dispose() {
    scheduleMicrotask(() => _barsInUse.value--);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.child;
}

/// Lays the toasts over [child], at the top centre of the window. More than
/// one fold into a stack (newest in front); hovering or tapping the stack
/// spreads it out. Swipe a toast sideways or up to dismiss it.
class ToastHost extends ConsumerStatefulWidget {
  const ToastHost({super.key, required this.child});
  final Widget child;

  @override
  ConsumerState<ToastHost> createState() => _ToastHostState();
}

class _ToastHostState extends ConsumerState<ToastHost> {
  /// Shown toasts plus those still animating away, newest first.
  final _items = <Toast>[];
  final _leaving = <int>{};
  final _heights = <int, double>{};
  var _hovered = false;
  var _expanded = false;
  Timer? _collapse;

  @override
  void dispose() {
    _collapse?.cancel();
    super.dispose();
  }

  void _sync(List<Toast> now) {
    final ids = {for (final t in now) t.id};
    for (final t in _items) {
      if (!ids.contains(t.id)) _leaving.add(t.id);
    }
    final old = {for (final t in _items) t.id: t};
    final merged = <Toast>[...now];
    // Keep leaving toasts where they were so they don't jump while fading.
    for (var i = 0; i < _items.length; i++) {
      final t = _items[i];
      if (ids.contains(t.id)) continue;
      merged.insert(i.clamp(0, merged.length), old[t.id]!);
    }
    _items
      ..clear()
      ..addAll(merged);
    if (now.length < 2) _expanded = false;
  }

  void _gone(int id) {
    if (!mounted) return;
    setState(() {
      _items.removeWhere((t) => t.id == id);
      _leaving.remove(id);
      _heights.remove(id);
    });
  }

  void _setHover(bool on) {
    _hovered = on;
    final c = ref.read(toastsProvider.notifier);
    on ? c.pause() : c.resume();
    setState(() {});
  }

  void _toggle() {
    _collapse?.cancel();
    setState(() => _expanded = !_expanded);
    if (_expanded) {
      _collapse = Timer(const Duration(seconds: 5), () {
        if (mounted) setState(() => _expanded = false);
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    ref.read(toastsProvider.notifier).l10n = Localizations.of<AppLocalizations>(
      context,
      AppLocalizations,
    );
    _sync(ref.watch(toastsProvider));
    final live = [
      for (final t in _items)
        if (!_leaving.contains(t.id)) t,
    ];
    final spread = (_hovered || _expanded) && live.length > 1;
    final first = live.isEmpty ? 0.0 : _heights[live.first.id] ?? 56;
    final height = live.isEmpty
        ? 0.0
        : spread
        ? live.fold(0.0, (h, t) => h + (_heights[t.id] ?? 56)) +
              _gap * (live.length - 1)
        : first + _peek * (live.length - 1);

    var y = 0.0;
    final targets = <int, ({double y, double scale, double fade})>{};
    for (var i = 0; i < live.length; i++) {
      final t = live[i];
      targets[t.id] = spread
          ? (y: y, scale: 1.0, fade: 1.0)
          : (
              y: _peek * i + first - (_heights[t.id] ?? first),
              scale: 1 - 0.05 * i,
              fade: i == 0 ? 1.0 : 0.9,
            );
      y += (_heights[t.id] ?? 56) + _gap;
    }

    final cards = <Widget>[
      // Older first, so the newest paints on top.
      for (final t in _items.reversed)
        _ToastSlot(
          key: ValueKey(t.id),
          toast: t,
          leaving: _leaving.contains(t.id),
          target: targets[t.id] ?? (y: 0.0, scale: 1.0, fade: 1.0),
          onSize: (h) {
            if (_heights[t.id] != h) setState(() => _heights[t.id] = h);
          },
          onGone: () => _gone(t.id),
          onDismiss: () => ref.read(toastsProvider.notifier).dismiss(t.id),
        ),
    ];

    return Stack(
      children: [
        widget.child,
        Positioned(
          top: 0,
          left: 0,
          right: 0,
          child: SafeArea(
            bottom: false,
            child: Align(
              alignment: Alignment.topCenter,
              child: ValueListenableBuilder(
                valueListenable: _barsInUse,
                builder: (context, bars, child) => AnimatedPadding(
                  duration: reduceMotion(context)
                      ? Duration.zero
                      : Durations.medium2,
                  curve: Easing.emphasizedDecelerate,
                  padding: EdgeInsets.fromLTRB(
                    12,
                    bars > 0 ? kToolbarHeight + 4 : 8,
                    12,
                    0,
                  ),
                  child: child,
                ),
                child: ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 560),
                  child: MouseRegion(
                    onEnter: (_) => _setHover(true),
                    onExit: (_) => _setHover(false),
                    child: GestureDetector(
                      behavior: HitTestBehavior.deferToChild,
                      // Screen readers reach folded cards as they are; the tap
                      // would become one of the whole window.
                      excludeFromSemantics: true,
                      onTap: live.length > 1 ? _toggle : null,
                      child: AnimatedContainer(
                        duration: Durations.medium2,
                        curve: Easing.emphasizedDecelerate,
                        height: height,
                        child: Stack(clipBehavior: Clip.none, children: cards),
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ],
    );
  }
}

class _ToastSlot extends StatefulWidget {
  const _ToastSlot({
    super.key,
    required this.toast,
    required this.leaving,
    required this.target,
    required this.onSize,
    required this.onGone,
    required this.onDismiss,
  });

  final Toast toast;
  final bool leaving;
  final ({double y, double scale, double fade}) target;
  final ValueChanged<double> onSize;
  final VoidCallback onGone;
  final VoidCallback onDismiss;

  @override
  State<_ToastSlot> createState() => _ToastSlotState();
}

class _ToastSlotState extends State<_ToastSlot> with TickerProviderStateMixin {
  late final _y = AnimationController.unbounded(vsync: this, value: -40);
  late final _scale = AnimationController.unbounded(vsync: this, value: 0.9);
  late final _presence = AnimationController(vsync: this);

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      _springTo();
      if (reduceMotion(context)) {
        _presence.value = 1;
      } else {
        _presence.animateWith(
          SpringSimulation(Springs.expressiveDefaultEffects, 0, 1, 0),
        );
      }
    });
  }

  void _springTo() {
    final t = widget.target;
    if (reduceMotion(context)) {
      _y.value = t.y;
      _scale.value = t.scale;
      return;
    }
    _y.animateWith(
      SpringSimulation(
        Springs.expressiveDefaultSpatial,
        _y.value,
        t.y,
        _y.velocity,
      ),
    );
    _scale.animateWith(
      SpringSimulation(
        Springs.expressiveDefaultSpatial,
        _scale.value,
        t.scale,
        _scale.velocity,
      ),
    );
  }

  @override
  void didUpdateWidget(_ToastSlot old) {
    super.didUpdateWidget(old);
    if (widget.leaving && !old.leaving) {
      _y.animateTo(
        _y.value - 24,
        duration: Durations.short4,
        curve: Easing.emphasizedAccelerate,
      );
      _presence
          .animateTo(
            0,
            duration: Durations.short4,
            curve: Easing.emphasizedAccelerate,
          )
          .whenCompleteOrCancel(widget.onGone);
    } else if (!widget.leaving && old.target != widget.target) {
      _springTo();
    }
  }

  @override
  void dispose() {
    _y.dispose();
    _scale.dispose();
    _presence.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final card = _Measure(
      onSize: widget.onSize,
      child: Dismissible(
        key: ValueKey('dismiss.${widget.toast.id}'),
        direction: DismissDirection.horizontal,
        onDismissed: (_) => widget.onDismiss(),
        child: GestureDetector(
          onVerticalDragEnd: (d) {
            if ((d.primaryVelocity ?? 0) < -200) widget.onDismiss();
          },
          child: ToastCard(toast: widget.toast),
        ),
      ),
    );
    return AnimatedBuilder(
      animation: Listenable.merge([_y, _scale, _presence]),
      builder: (context, child) {
        final p = _presence.value.clamp(0.0, 1.0);
        return Positioned(
          top: _y.value,
          left: 0,
          right: 0,
          child: IgnorePointer(
            ignoring: widget.leaving,
            child: Opacity(
              opacity: (p * widget.target.fade).clamp(0.0, 1.0),
              child: Transform.scale(
                scale: _scale.value * (0.92 + 0.08 * _presence.value),
                // From the bottom edge, so a folded card still peeks out.
                alignment: Alignment.bottomCenter,
                child: child,
              ),
            ),
          ),
        );
      },
      child: card,
    );
  }
}

/// The toast itself: icon, message, optional action.
class ToastCard extends StatelessWidget {
  const ToastCard({super.key, required this.toast});
  final Toast toast;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final c = toastColors(theme, toast.tone);
    final icon = toast.icon;
    final action = toast.action;
    return Semantics(
      liveRegion: true,
      container: true,
      child: Material(
        key: toast.key,
        color: c.bg,
        elevation: 3,
        shadowColor: Colors.black54,
        shape: RoundedRectangleBorder(borderRadius: Corners.of(context, 20)),
        child: AnimatedSize(
          duration: Durations.medium2,
          curve: Easing.emphasizedDecelerate,
          alignment: Alignment.topCenter,
          child: Padding(
            padding: EdgeInsets.fromLTRB(
              icon == null ? 20 : 12,
              6,
              action == null ? 20 : 8,
              6,
            ),
            child: ConstrainedBox(
              constraints: const BoxConstraints(minHeight: 44),
              child: Row(
                children: [
                  if (icon != null) ...[
                    _ToastIcon(toast: toast, color: c.accent, fg: c.fg),
                    const SizedBox(width: 12),
                  ],
                  Expanded(
                    child: AnimatedSwitcher(
                      duration: Durations.short4,
                      layoutBuilder: (cur, prev) => Stack(
                        alignment: Alignment.centerLeft,
                        children: [...prev, ?cur],
                      ),
                      child: Text(
                        toast.message,
                        key: ValueKey(toast.message),
                        maxLines: 3,
                        overflow: TextOverflow.ellipsis,
                        style: theme.textTheme.bodyMedium?.copyWith(
                          color: c.fg,
                        ),
                      ),
                    ),
                  ),
                  if (action != null) ...[
                    const SizedBox(width: 8),
                    TextButton(
                      key: action.key,
                      style: TextButton.styleFrom(
                        foregroundColor: toast.tone == ToastTone.neutral
                            ? c.accent
                            : c.fg,
                        textStyle: theme.textTheme.labelLarge?.copyWith(
                          fontWeight: FontWeight.w700,
                        ),
                      ),
                      onPressed: action.onPressed,
                      child: Text(action.label),
                    ),
                  ],
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// The tone's icon: inside a ring that runs out with an undo window, or a
/// spinning ring once work is under way with no window left.
class _ToastIcon extends StatelessWidget {
  const _ToastIcon({
    required this.toast,
    required this.color,
    required this.fg,
  });
  final Toast toast;
  final Color color;
  final Color fg;

  @override
  Widget build(BuildContext context) {
    final glyph = PopOnChange(
      value: toast.tone,
      child: Icon(
        toast.icon,
        size: 20,
        color: toast.tone == ToastTone.neutral ? fg : color,
      ),
    );
    if (toast.tone != ToastTone.progress) {
      return SizedBox.square(dimension: 32, child: Center(child: glyph));
    }
    final deadline = toast.deadline;
    final left = deadline?.difference(DateTime.now());
    final ring = left == null || left <= Duration.zero
        ? CircularProgressIndicator(strokeWidth: 2.5, color: color)
        : TweenAnimationBuilder<double>(
            key: ValueKey(deadline),
            tween: Tween(begin: 1, end: 0),
            duration: left,
            builder: (context, v, _) => CircularProgressIndicator(
              value: v,
              strokeWidth: 2.5,
              color: color,
              backgroundColor: color.withValues(alpha: 0.2),
            ),
          );
    return SizedBox.square(
      dimension: 32,
      child: Stack(
        alignment: Alignment.center,
        children: [
          Positioned.fill(child: ring),
          glyph,
        ],
      ),
    );
  }
}

/// Reports its child's height after layout.
class _Measure extends SingleChildRenderObjectWidget {
  const _Measure({required this.onSize, super.child});
  final ValueChanged<double> onSize;

  @override
  RenderObject createRenderObject(BuildContext context) =>
      _RenderMeasure(onSize);

  @override
  void updateRenderObject(BuildContext context, _RenderMeasure r) =>
      r.onSize = onSize;
}

class _RenderMeasure extends RenderProxyBox {
  _RenderMeasure(this.onSize);
  ValueChanged<double> onSize;
  double? _last;

  @override
  void performLayout() {
    super.performLayout();
    final h = size.height;
    if (h == _last) return;
    _last = h;
    WidgetsBinding.instance.addPostFrameCallback((_) => onSize(h));
  }
}
