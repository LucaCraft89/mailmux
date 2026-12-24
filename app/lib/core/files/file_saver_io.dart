import 'dart:io';
import 'dart:typed_data';

import 'package:path_provider/path_provider.dart';
import 'package:url_launcher/url_launcher.dart';

Future<String?> saveBytes(String filename, Uint8List bytes) async {
  Directory? dir;
  try {
    dir = await getDownloadsDirectory();
  } catch (_) {}
  if (dir == null && Platform.isAndroid) {
    dir = await getExternalStorageDirectory();
  }
  dir ??= await getApplicationDocumentsDirectory();
  await dir.create(recursive: true);
  var file = File('${dir.path}${Platform.pathSeparator}$filename');
  // Do not overwrite: "name (1).ext", "name (2).ext", ...
  var n = 1;
  final dot = filename.lastIndexOf('.');
  final base = dot > 0 ? filename.substring(0, dot) : filename;
  final ext = dot > 0 ? filename.substring(dot) : '';
  while (await file.exists()) {
    file = File('${dir.path}${Platform.pathSeparator}$base ($n)$ext');
    n++;
  }
  await file.writeAsBytes(bytes, flush: true);
  return file.path;
}

Future<bool> downloadFrom(Uri url) =>
    launchUrl(url, mode: LaunchMode.externalApplication);
