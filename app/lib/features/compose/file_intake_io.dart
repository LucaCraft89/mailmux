import 'dart:io';
import 'dart:ui' as ui;

import 'package:desktop_drop/desktop_drop.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:pasteboard/pasteboard.dart';

import 'body_editor.dart' show PickedFile, guessContentType;
import 'file_intake.dart';

bool get _desktop => Platform.isWindows || Platform.isLinux || Platform.isMacOS;

/// Desktop: watches for the paste shortcut and, alongside the normal text
/// paste, sends clipboard files (copied in the file manager) or a clipboard
/// image to the active composer. Android keyboards insert images through the
/// text field itself, so nothing happens there.
void installFileIntake(FileIntake intake) {
  if (!_desktop) return;
  HardwareKeyboard.instance.addHandler((event) {
    if (event is KeyDownEvent && intake.accepting && _isPaste(event)) {
      _readClipboard().then((files) {
        if (files.isNotEmpty) intake.deliver(files);
      });
    }
    // Never consumed: a text paste still goes ahead.
    return false;
  });
}

bool _isPaste(KeyDownEvent e) {
  final kb = HardwareKeyboard.instance;
  final mod = Platform.isMacOS ? kb.isMetaPressed : kb.isControlPressed;
  return (mod && e.logicalKey == LogicalKeyboardKey.keyV) ||
      (kb.isShiftPressed && e.logicalKey == LogicalKeyboardKey.insert);
}

Future<List<PickedFile>> _readClipboard() async {
  try {
    final paths = await Pasteboard.files();
    if (paths.isNotEmpty) return await _readPaths(paths);
    final image = await Pasteboard.image;
    if (image == null || image.isEmpty) return const [];
    return [PickedFile('pasted.png', await toPng(image), 'image/png')];
  } on Exception catch (e) {
    debugPrint('clipboard read failed: $e');
    return const [];
  }
}

Future<List<PickedFile>> _readPaths(Iterable<String> paths) async {
  final out = <PickedFile>[];
  for (final path in paths) {
    final f = File(path);
    if (!await f.exists()) continue; // a folder, or gone
    final name = path.split(RegExp(r'[/\\]')).last;
    out.add(PickedFile(name, await f.readAsBytes(), guessContentType(name)));
  }
  return out;
}

/// Re-encodes clipboard image bytes (Windows hands over a BMP) as PNG.
Future<Uint8List> toPng(Uint8List bytes) async {
  if (bytes.length > 8 &&
      bytes[0] == 0x89 &&
      bytes[1] == 0x50 &&
      bytes[2] == 0x4E &&
      bytes[3] == 0x47) {
    return bytes;
  }
  final codec = await ui.instantiateImageCodec(bytes);
  final frame = await codec.getNextFrame();
  final png = await frame.image.toByteData(format: ui.ImageByteFormat.png);
  frame.image.dispose();
  codec.dispose();
  if (png == null) throw const FormatException('image could not be encoded');
  return png.buffer.asUint8List();
}

/// Desktop: files dropped anywhere on the window go to the active composer,
/// with its drop zone shown while dragging.
Widget wrapDropTarget(Widget child) {
  if (!_desktop) return child;
  final intake = FileIntake.instance;
  return DropTarget(
    onDragEntered: (_) {
      if (intake.accepting) intake.dragging(true);
    },
    onDragExited: (_) => intake.dragging(false),
    onDragDone: (details) async {
      if (!intake.accepting) return;
      final paths = [
        for (final f in details.files)
          if (f is! DropItemDirectory) f.path,
      ];
      intake.deliver(await _readPaths(paths));
    },
    child: child,
  );
}
