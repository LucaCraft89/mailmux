import 'dart:typed_data';

import 'file_saver_io.dart'
    if (dart.library.js_interop) 'file_saver_web.dart'
    as impl;

/// Saves downloaded bytes. Web: browser download. Native: the Downloads
/// folder (Windows) or the app's external files folder (Android).
/// Returns the saved path, or null when the browser handled it.
Future<String?> saveBytes(String filename, Uint8List bytes) =>
    impl.saveBytes(safeFilename(filename), bytes);

/// Strips path separators and control characters from a server filename.
String safeFilename(String name) {
  final cleaned = name.replaceAll(RegExp(r'[\\/:*?"<>|\x00-\x1f]'), '_').trim();
  if (cleaned.isEmpty || cleaned == '.' || cleaned == '..') return 'attachment';
  return cleaned.length > 150
      ? cleaned.substring(cleaned.length - 150)
      : cleaned;
}
