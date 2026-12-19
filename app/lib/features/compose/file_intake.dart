import 'package:flutter/widgets.dart' show Widget;

import 'body_editor.dart' show PickedFile;
import 'file_intake_io.dart'
    if (dart.library.js_interop) 'file_intake_web.dart'
    as platform;

/// Receives files pasted or dropped onto the page.
abstract interface class FileIntakeTarget {
  void onFilesArrived(List<PickedFile> files);

  /// Files are being dragged over the page (true) or the drag ended (false).
  void onDragging(bool dragging);
}

/// Routes pasted and dropped files to the composer the user worked in last.
/// Each editor registers when its body gets focus and unregisters on dispose;
/// the platform part (web: document listeners; desktop: the paste shortcut
/// and a window drop target) feeds [deliver] and [dragging].
class FileIntake {
  FileIntake._();
  static final instance = FileIntake._();

  final _targets = <FileIntakeTarget>[];
  bool _installed = false;
  bool _dragging = false;

  /// Wraps the app so files can be dropped on the window (desktop only).
  static Widget wrap(Widget child) => platform.wrapDropTarget(child);

  FileIntakeTarget? get active => _targets.isEmpty ? null : _targets.last;

  /// Makes [t] the target (moving it to the top if already registered).
  void activate(FileIntakeTarget t) {
    _targets
      ..remove(t)
      ..add(t);
    if (!_installed) {
      _installed = true;
      platform.installFileIntake(this);
    }
  }

  void remove(FileIntakeTarget t) {
    if (_dragging && identical(active, t)) t.onDragging(false);
    _targets.remove(t);
  }

  /// Whether a paste or drop with files should be taken from the browser.
  bool get accepting => _targets.isNotEmpty;

  void deliver(List<PickedFile> files) {
    dragging(false);
    if (files.isNotEmpty) active?.onFilesArrived(files);
  }

  void dragging(bool on) {
    if (on == _dragging) return;
    _dragging = on;
    active?.onDragging(on);
  }
}
