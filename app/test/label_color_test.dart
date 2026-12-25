import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/features/mail/labels.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  test('a label is readable on its chip in both themes', () {
    for (final brightness in Brightness.values) {
      final cs = ColorScheme.fromSeed(
        seedColor: const Color(0xFF228B22),
        brightness: brightness,
      );
      for (final hex in ['#1565c0', '#ad1457', '#000000', '#fff']) {
        final c = labelColor(cs, hex);
        final chip = Color.alphaBlend(c.withValues(alpha: 0.14), cs.surface);
        final a = c.computeLuminance() + 0.05;
        final b = chip.computeLuminance() + 0.05;
        expect(
          a > b ? a / b : b / a,
          greaterThan(4),
          reason: '$hex $brightness',
        );
      }
    }
  });
}
