import 'dart:math' as math;

import 'package:flutter/physics.dart';
import 'package:material_ui/material_ui.dart';

/// Whether the platform asked for reduced motion.
bool reduceMotion(BuildContext context) =>
    MediaQuery.maybeDisableAnimationsOf(context) ?? false;

/// Animates a double toward [target] with a Material spring, keeping the
/// velocity when the target changes mid-flight (hover in, out, in again).
class SpringBuilder extends StatefulWidget {
  const SpringBuilder({
    super.key,
    required this.target,
    required this.builder,
    this.spring = Springs.expressiveFastSpatial,
    this.child,
  });

  final double target;
  final SpringDescription spring;
  final ValueWidgetBuilder<double> builder;
  final Widget? child;

  @override
  State<SpringBuilder> createState() => _SpringBuilderState();
}

class _SpringBuilderState extends State<SpringBuilder>
    with SingleTickerProviderStateMixin {
  late final AnimationController _c = AnimationController.unbounded(
    vsync: this,
    value: widget.target,
  );

  @override
  void didUpdateWidget(SpringBuilder old) {
    super.didUpdateWidget(old);
    if (old.target == widget.target) return;
    if (reduceMotion(context)) {
      _c.value = widget.target;
      return;
    }
    _c.animateWith(
      SpringSimulation(widget.spring, _c.value, widget.target, _c.velocity),
    );
  }

  @override
  void dispose() {
    _c.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AnimatedBuilder(
    animation: _c,
    builder: (context, child) => widget.builder(context, _c.value, child),
    child: widget.child,
  );
}

/// Tracks hover and press over [child] and hands 0 (idle) to 1 (active) to
/// [builder], sprung, so icons can react the way M3 Expressive ones do.
class HoverSpring extends StatefulWidget {
  const HoverSpring({super.key, required this.builder, this.enabled = true});
  final Widget Function(BuildContext context, double t) builder;
  final bool enabled;

  @override
  State<HoverSpring> createState() => _HoverSpringState();
}

class _HoverSpringState extends State<HoverSpring> {
  bool _hover = false;
  bool _pressed = false;

  @override
  Widget build(BuildContext context) {
    final active = widget.enabled && (_hover || _pressed);
    return MouseRegion(
      onEnter: (_) => setState(() => _hover = true),
      onExit: (_) => setState(() => _hover = false),
      child: Listener(
        onPointerDown: (_) => setState(() => _pressed = true),
        onPointerUp: (_) => setState(() => _pressed = false),
        onPointerCancel: (_) => setState(() => _pressed = false),
        child: SpringBuilder(
          target: active ? 1 : 0,
          builder: (context, t, _) => widget.builder(context, t),
        ),
      ),
    );
  }
}

/// An [IconButton] whose icon animates on hover and press (see [MotionIcon]).
class MotionIconButton extends StatelessWidget {
  const MotionIconButton({
    super.key,
    required this.icon,
    required this.onPressed,
    this.tooltip,
    this.color,
  });
  final IconData icon;
  final VoidCallback? onPressed;
  final String? tooltip;
  final Color? color;

  @override
  Widget build(BuildContext context) => HoverSpring(
    enabled: onPressed != null,
    builder: (context, t) => IconButton(
      tooltip: tooltip,
      onPressed: onPressed,
      color: color,
      icon: MotionIcon(icon, t: t),
    ),
  );
}

/// [icon] drawn at animation progress [t] (0 idle, 1 hovered; springs may
/// overshoot past 1). Known icons get their own motion; others lift a bit.
class MotionIcon extends StatelessWidget {
  const MotionIcon(this.icon, {super.key, required this.t, this.size});
  final IconData icon;
  final double t;
  final double? size;

  static final _trash = {Icons.delete_outline, Icons.delete};
  static final _wiggle = {
    Icons.report_outlined,
    Icons.report_off_outlined,
    Icons.notifications_outlined,
    Icons.schedule_send_outlined,
    Icons.schedule_outlined,
  };

  @override
  Widget build(BuildContext context) {
    final s = size ?? IconTheme.of(context).size ?? 24;
    if (_trash.contains(icon)) {
      return TrashIcon(open: t, size: s, filled: icon == Icons.delete);
    }
    final glyph = Icon(icon, size: s);
    final u = s / 24; // offsets are in 24 px icon units
    // A bump that rises and settles back: 0 at t=0 and t=1.
    final bump = math.sin(math.pi * t.clamp(0.0, 1.2));
    return switch (icon) {
      Icons.archive_outlined || Icons.unarchive_outlined => Transform.translate(
        offset: Offset(0, 2 * u * t),
        child: Transform.scale(scaleY: 1 - 0.08 * t, child: glyph),
      ),
      Icons.move_to_inbox || Icons.inbox_outlined => Transform.translate(
        offset: Offset(0, 2.5 * u * bump),
        child: glyph,
      ),
      Icons.drive_file_move_outlined ||
      Icons.forward_outlined ||
      Icons.arrow_forward => Transform.translate(
        offset: Offset(2.5 * u * t, 0),
        child: glyph,
      ),
      Icons.reply || Icons.reply_all => Transform.translate(
        offset: Offset(-2.5 * u * t, 0),
        child: glyph,
      ),
      Icons.send || Icons.send_outlined => Transform.translate(
        offset: Offset(3 * u * t, -1.5 * u * t),
        child: Transform.rotate(angle: -0.25 * t, child: glyph),
      ),
      Icons.edit_outlined || Icons.edit => Transform.rotate(
        angle: -0.3 * bump,
        alignment: Alignment.bottomLeft,
        child: glyph,
      ),
      Icons.settings_outlined ||
      Icons.refresh => Transform.rotate(angle: math.pi / 2 * t, child: glyph),
      Icons.close ||
      Icons.clear => Transform.rotate(angle: math.pi / 2 * t, child: glyph),
      Icons.search => Transform.rotate(angle: -0.25 * t, child: glyph),
      _ when _wiggle.contains(icon) => Transform.rotate(
        angle: 0.35 * math.sin(2 * math.pi * t.clamp(0.0, 1.2)),
        child: glyph,
      ),
      _ => Transform.translate(offset: Offset(0, -1.5 * u * t), child: glyph),
    };
  }
}

/// The Material "delete" glyph with its lid as a separate part that tilts
/// open around its left end, like Gmail's trash icon.
class TrashIcon extends StatelessWidget {
  const TrashIcon({
    super.key,
    required this.open,
    this.size = 24,
    this.filled = false,
    this.color,
  });

  /// 0 closed, 1 open (may overshoot).
  final double open;
  final double size;
  final bool filled;
  final Color? color;

  @override
  Widget build(BuildContext context) {
    final theme = IconTheme.of(context);
    final c = color ?? theme.color ?? Theme.of(context).colorScheme.onSurface;
    return SizedBox.square(
      dimension: size,
      child: CustomPaint(painter: _TrashPainter(open, c, filled)),
    );
  }
}

class _TrashPainter extends CustomPainter {
  _TrashPainter(this.open, this.color, this.filled);
  final double open;
  final Color color;
  final bool filled;

  @override
  void paint(Canvas canvas, Size size) {
    canvas.scale(size.width / 24, size.height / 24);
    final paint = Paint()
      ..color = color
      ..isAntiAlias = true;

    // Can (Material path: M18 7H6v12c0 1.1.9 2 2 2h8c1.1 0 2-.9 2-2V7z,
    // with the inner M16 9v10H8V9h8 cut out for the outlined variant).
    final body = Path()
      ..fillType = PathFillType.evenOdd
      ..addRRect(
        RRect.fromLTRBAndCorners(
          6,
          7,
          18,
          21,
          bottomLeft: const Radius.circular(2),
          bottomRight: const Radius.circular(2),
        ),
      );
    if (!filled) body.addRect(const Rect.fromLTRB(8, 9, 16, 19));
    canvas.drawPath(body, paint);

    // Lid: M15.5 4l-1-1h-5l-1 1H5v2h14V4z, hinged at its left end.
    final lid = Path()
      ..moveTo(15.5, 4)
      ..lineTo(14.5, 3)
      ..lineTo(9.5, 3)
      ..lineTo(8.5, 4)
      ..lineTo(5, 4)
      ..lineTo(5, 6)
      ..lineTo(19, 6)
      ..lineTo(19, 4)
      ..close();
    canvas
      ..save()
      ..translate(5, 6 - 1.2 * open)
      ..rotate(-0.42 * open)
      ..translate(-5, -6)
      ..drawPath(lid, paint)
      ..restore();
  }

  @override
  bool shouldRepaint(_TrashPainter old) =>
      old.open != open || old.color != color || old.filled != filled;
}

/// Pops [child] (scale up and back with a bouncy spring) whenever [value]
/// changes, e.g. a star being toggled.
class PopOnChange extends StatefulWidget {
  const PopOnChange({super.key, required this.value, required this.child});
  final Object? value;
  final Widget child;

  @override
  State<PopOnChange> createState() => _PopOnChangeState();
}

class _PopOnChangeState extends State<PopOnChange>
    with SingleTickerProviderStateMixin {
  late final AnimationController _c = AnimationController.unbounded(
    vsync: this,
  );

  @override
  void didUpdateWidget(PopOnChange old) {
    super.didUpdateWidget(old);
    if (old.value != widget.value && !reduceMotion(context)) {
      // Start with an outward kick and let the spring settle at 0.
      _c.animateWith(SpringSimulation(Springs.expressiveFastSpatial, 0, 0, 12));
    }
  }

  @override
  void dispose() {
    _c.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AnimatedBuilder(
    animation: _c,
    builder: (context, child) =>
        Transform.scale(scale: 1 + 0.35 * _c.value, child: child),
    child: widget.child,
  );
}

/// Grows in or collapses away (height and opacity), for list rows that
/// arrive or leave. Calls [onDone] when a collapse finishes.
class SizeFade extends StatefulWidget {
  const SizeFade({
    super.key,
    required this.child,
    this.leaving = false,
    this.appear = true,
    this.onDone,
  });
  final Widget child;
  final bool leaving;

  /// Grow in when first built; false starts fully shown.
  final bool appear;
  final VoidCallback? onDone;

  @override
  State<SizeFade> createState() => _SizeFadeState();
}

class _SizeFadeState extends State<SizeFade>
    with SingleTickerProviderStateMixin {
  late final AnimationController _c = AnimationController(
    vsync: this,
    duration: Durations.medium2,
    reverseDuration: Durations.medium1,
    value: widget.leaving || !widget.appear ? 1 : 0,
  );

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => _run());
  }

  @override
  void didUpdateWidget(SizeFade old) {
    super.didUpdateWidget(old);
    if (old.leaving != widget.leaving) _run();
  }

  void _run() {
    if (!mounted) return;
    if (!widget.leaving && _c.value == 1) return;
    if (reduceMotion(context)) {
      _c.value = widget.leaving ? 0 : 1;
      if (widget.leaving) widget.onDone?.call();
      return;
    }
    if (widget.leaving) {
      _c.reverse().whenComplete(() {
        if (mounted) widget.onDone?.call();
      });
    } else {
      _c.forward();
    }
  }

  @override
  void dispose() {
    _c.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final curve = CurvedAnimation(
      parent: _c,
      curve: Easing.emphasizedDecelerate,
      reverseCurve: Easing.emphasizedAccelerate,
    );
    return SizeTransition(
      sizeFactor: curve,
      alignment: Alignment.topCenter,
      child: FadeTransition(
        opacity: curve,
        child: IgnorePointer(ignoring: widget.leaving, child: widget.child),
      ),
    );
  }
}

/// Material "fade through" between unrelated content (folders, threads):
/// the old child fades out, the new one fades in while scaling up a touch.
class FadeThrough extends StatelessWidget {
  const FadeThrough({super.key, required this.child});
  final Widget child;

  @override
  Widget build(BuildContext context) => AnimatedSwitcher(
    duration: reduceMotion(context) ? Duration.zero : Durations.medium2,
    reverseDuration: reduceMotion(context) ? Duration.zero : Durations.short3,
    switchInCurve: Easing.emphasizedDecelerate,
    switchOutCurve: Easing.standardAccelerate,
    layoutBuilder: (current, previous) => Stack(
      alignment: Alignment.topCenter,
      fit: StackFit.expand,
      children: [...previous, ?current],
    ),
    transitionBuilder: (child, a) => FadeTransition(
      opacity: a,
      child: ScaleTransition(
        scale: Tween(begin: 0.96, end: 1.0).animate(a),
        child: child,
      ),
    ),
    child: child,
  );
}
