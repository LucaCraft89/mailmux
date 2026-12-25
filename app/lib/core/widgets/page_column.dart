import 'package:flutter/rendering.dart';
import 'package:flutter/widgets.dart';

/// A page's content in a column of at most [maxWidth], centred. Unlike with a
/// plain [Center], the wheel scrolls it from the space beside it too.
class PageColumn extends SingleChildRenderObjectWidget {
  const PageColumn({super.key, required this.maxWidth, required super.child});

  final double maxWidth;

  @override
  RenderObject createRenderObject(BuildContext context) =>
      _RenderPageColumn(maxWidth);

  @override
  void updateRenderObject(BuildContext context, RenderObject renderObject) =>
      (renderObject as _RenderPageColumn).maxWidth = maxWidth;
}

class _RenderPageColumn extends RenderShiftedBox {
  _RenderPageColumn(this._maxWidth) : super(null);

  double _maxWidth;
  set maxWidth(double v) {
    if (v == _maxWidth) return;
    _maxWidth = v;
    markNeedsLayout();
  }

  BoxConstraints _inner(BoxConstraints c) =>
      c.loosen().enforce(BoxConstraints(maxWidth: _maxWidth));

  @override
  Size computeDryLayout(BoxConstraints constraints) => constraints.constrain(
    constraints.biggest.isFinite
        ? constraints.biggest
        : child?.getDryLayout(_inner(constraints)) ?? Size.zero,
  );

  @override
  void performLayout() {
    final c = child!..layout(_inner(constraints), parentUsesSize: true);
    size = constraints.constrain(
      Size(
        constraints.hasBoundedWidth ? constraints.maxWidth : c.size.width,
        constraints.hasBoundedHeight ? constraints.maxHeight : c.size.height,
      ),
    );
    (c.parentData! as BoxParentData).offset = Alignment.center.alongOffset(
      size - c.size as Offset,
    );
  }

  @override
  bool hitTestChildren(BoxHitTestResult result, {required Offset position}) {
    if (super.hitTestChildren(result, position: position)) return true;
    final c = child!;
    final at = position - (c.parentData! as BoxParentData).offset;
    if (at.dy < 0 || at.dy >= c.size.height) return false;
    // Beside the column: what scrolls there gets the event, but none of what
    // it shows, so that nothing lights up or is pressed.
    final there = BoxHitTestResult();
    c.hitTest(there, position: Offset(at.dx < 0 ? 0 : c.size.width - 1, at.dy));
    final path = there.path.map((e) => e.target).toList();
    final from = path.indexWhere((t) => t is RenderAbstractViewport);
    if (from < 0) return false;
    for (final t in path.skip(from)) {
      if (t is RenderBox) result.add(BoxHitTestEntry(t, position));
    }
    return true;
  }
}
