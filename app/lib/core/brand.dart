import 'package:flutter/widgets.dart';

/// The logo without its background (`brand/make.mjs`), in the app's colours.
class MailmuxMark extends StatelessWidget {
  const MailmuxMark({super.key, this.size = 24, required this.color});
  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) => CustomPaint(
    size: Size.square(size),
    painter: _MarkPainter(color),
    isComplex: false,
  );
}

class _MarkPainter extends CustomPainter {
  const _MarkPainter(this.color);
  final Color color;

  /// Half of an M from its left foot to the middle, mirrored on the right.
  static Path _m(double left, double foot, double top, double dip) {
    const middle = 256.0;
    final shoulder = left + (middle - left) * 0.25;
    Path half(double s) {
      double x(double v) => middle + s * (v - middle);
      return Path()
        ..moveTo(x(left), foot)
        ..lineTo(x(left), top + 48 * (middle - left) / 144)
        ..quadraticBezierTo(x(left), top, x(shoulder), top + 32)
        ..lineTo(x(middle), dip);
    }

    return half(1)..addPath(half(-1), Offset.zero);
  }

  @override
  void paint(Canvas canvas, Size size) {
    // The drawing is 330 wide and stands in the middle of 512.
    final s = size.width / 340;
    canvas
      ..translate(size.width / 2, size.height / 2)
      ..scale(s)
      ..translate(-256, -266);
    final p = Paint()
      ..style = PaintingStyle.stroke
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..strokeWidth = 42;
    canvas
      ..drawPath(_m(112, 372, 140, 268), p..color = color)
      ..drawPath(
        _m(184, 372, 268, 338),
        p..color = color.withValues(alpha: 0.5),
      );
  }

  @override
  bool shouldRepaint(_MarkPainter old) => old.color != color;
}

/// Set by release builds (`--dart-define`).
const appVersion = String.fromEnvironment(
  'MAILMUX_VERSION',
  defaultValue: 'development',
);
final sourceUrl = Uri.parse('https://github.com/LucaCraft89/mailmux');
