import 'dart:js_interop';

import 'package:flutter/widgets.dart' show Widget;
import 'package:web/web.dart' as web;

import 'body_editor.dart' show PickedFile, guessContentType;
import 'file_intake.dart';

/// Document-level listeners: images pasted into the composer and files
/// dropped anywhere on the page go to the active composer instead of the
/// browser (which would otherwise open a dropped file in the tab).
void installFileIntake(FileIntake intake) {
  bool hasFiles(web.DataTransfer? d) {
    if (d == null) return false;
    final types = d.types.toDart;
    return types.any((t) => t.toDart == 'Files');
  }

  web.document.addEventListener(
    'paste',
    ((web.ClipboardEvent e) {
      final files = e.clipboardData?.files;
      if (!intake.accepting || files == null || files.length == 0) return;
      e.preventDefault();
      _read(files).then(intake.deliver);
    }).toJS,
    true.toJS,
  );
  web.document.addEventListener(
    'dragover',
    ((web.DragEvent e) {
      if (!intake.accepting || !hasFiles(e.dataTransfer)) return;
      e.preventDefault();
      e.dataTransfer?.dropEffect = 'copy';
      intake.dragging(true);
    }).toJS,
  );
  web.document.addEventListener(
    'dragleave',
    ((web.DragEvent e) {
      // Leaving the window, not just moving between elements.
      if (e.relatedTarget == null) intake.dragging(false);
    }).toJS,
  );
  web.document.addEventListener(
    'drop',
    ((web.DragEvent e) {
      final files = e.dataTransfer?.files;
      if (!intake.accepting || files == null) return;
      e.preventDefault();
      if (files.length == 0) {
        intake.dragging(false);
        return;
      }
      _read(files).then(intake.deliver);
    }).toJS,
  );
}

Future<List<PickedFile>> _read(web.FileList list) async {
  final out = <PickedFile>[];
  for (var i = 0; i < list.length; i++) {
    final f = list.item(i);
    if (f == null) continue;
    final buf = await f.arrayBuffer().toDart;
    final name = f.name.isEmpty ? 'pasted-${i + 1}' : f.name;
    out.add(
      PickedFile(
        name,
        buf.toDart.asUint8List(),
        f.type.isEmpty ? guessContentType(name) : f.type,
      ),
    );
  }
  return out;
}

/// The composer listens on the document instead (see [installFileIntake]).
///
/// The desktop plugin listens on the web too. It fails on anything that is
/// no file, and keeps dropped files in memory. All that is wanted of it is
/// that a file dropped outside the composer does not replace the app.
Widget wrapDropTarget(Widget child) {
  final stay = ((web.DragEvent e) => e.preventDefault()).toJS;
  web.window
    ..ondragenter = stay
    ..ondragover = stay
    ..ondragleave = null
    ..ondrop = stay;
  return child;
}
