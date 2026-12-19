import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/features/compose/file_intake_io.dart';

/// A 2x1 24-bit BMP, as the Windows clipboard hands images over.
Uint8List bmp() {
  final b = ByteData(62);
  b
    ..setUint8(0, 0x42)
    ..setUint8(1, 0x4D)
    ..setUint32(2, 62, Endian.little) // file size
    ..setUint32(10, 54, Endian.little) // pixel data offset
    ..setUint32(14, 40, Endian.little) // BITMAPINFOHEADER
    ..setInt32(18, 2, Endian.little) // width
    ..setInt32(22, 1, Endian.little) // height
    ..setUint16(26, 1, Endian.little) // planes
    ..setUint16(28, 24, Endian.little) // bits per pixel
    ..setUint32(34, 8, Endian.little); // image size (row padded to 4)
  // Pixels (BGR): red, blue.
  for (final (i, v) in [0, 0, 255, 255, 0, 0].indexed) {
    b.setUint8(54 + i, v);
  }
  return b.buffer.asUint8List();
}

void main() {
  testWidgets('clipboard BMP becomes PNG; PNG passes through', (tester) async {
    await tester.runAsync(() async {
      final png = await toPng(bmp());
      expect(png.sublist(0, 4), [0x89, 0x50, 0x4E, 0x47]);
      expect(await toPng(png), same(png));
    });
  });
}
