import 'dart:js_interop';
import 'dart:typed_data';

import 'package:web/web.dart' as web;

Future<String?> saveBytes(String filename, Uint8List bytes) async {
  // Always octet-stream so the browser downloads instead of rendering.
  final blob = web.Blob(
    [bytes.toJS].toJS,
    web.BlobPropertyBag(type: 'application/octet-stream'),
  );
  final url = web.URL.createObjectURL(blob);
  final a = web.HTMLAnchorElement()
    ..href = url
    ..download = filename
    ..style.display = 'none';
  web.document.body?.append(a);
  a.click();
  a.remove();
  Future<void>.delayed(
    const Duration(seconds: 30),
    () => web.URL.revokeObjectURL(url),
  );
  return null;
}

Future<bool> downloadFrom(Uri url) async {
  final a = web.HTMLAnchorElement()
    ..href = '$url'
    ..download = ''
    ..style.display = 'none';
  web.document.body?.append(a);
  a.click();
  a.remove();
  return true;
}
