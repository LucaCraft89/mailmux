import 'dart:async';
import 'dart:js_interop';
import 'dart:math';

import 'package:flutter/gestures.dart';
import 'package:flutter/widgets.dart';
import 'package:web/web.dart' as web;

bool htmlViewSupported() => true;

const canPrint = true;

/// Prints [document] from a frame of its own, without scripts like the rest.
void printDocument(String document) {
  final f = web.document.createElement('iframe') as web.HTMLIFrameElement;
  f.setAttribute('sandbox', 'allow-same-origin allow-modals');
  f.setAttribute('referrerpolicy', 'no-referrer');
  // Out of sight, but laid out: a hidden frame prints nothing.
  f.style
    ..position = 'fixed'
    ..left = '-10000px'
    ..width = '800px'
    ..height = '600px'
    ..border = 'none';
  f.addEventListener(
    'load',
    ((web.Event _) {
      f.contentWindow?.print();
      // Phones print from the frame after the call returned.
      Timer(const Duration(minutes: 5), () => f.remove());
    }).toJS,
  );
  f.srcdoc = document.toJS;
  web.document.body?.append(f);
}

/// A sandboxed iframe: no scripts, no forms and no top navigation. Popups are
/// allowed, and escape the sandbox, only so that links (which the document
/// targets at `_blank`) open as normal pages in a new tab. It counts as the
/// same origin so that this app can measure it; without scripts, nothing in
/// it can reach back.
Widget buildHtmlView(
  String document, {
  required String background,
  required void Function(double height) onHeight,
  required ScrollPosition? Function() scroll,
}) {
  return HtmlElementView.fromTagName(
    key: ValueKey(document.hashCode),
    tagName: 'iframe',
    onElementCreated: (Object el) {
      final f = el as web.HTMLIFrameElement;
      f.setAttribute(
        'sandbox',
        'allow-same-origin allow-popups allow-popups-to-escape-sandbox',
      );
      f.setAttribute('referrerpolicy', 'no-referrer');
      f.style.border = 'none';
      f.style.width = '100%';
      f.style.height = '100%';
      f.style.backgroundColor = background;
      final frame = _Frame(f, onHeight, scroll);
      f.addEventListener('load', ((web.Event _) => frame.loaded()).toJS);
      f.srcdoc = document.toJS;
    },
  );
}

class _Frame {
  _Frame(this.frame, this.onHeight, this.scroll);
  final web.HTMLIFrameElement frame;
  final void Function(double height) onHeight;
  final ScrollPosition? Function() scroll;

  int _width = 0;
  bool _passesOn = false;
  Drag? _drag;
  int? _pointer;
  double _lastY = 0;
  VelocityTracker? _speed;

  void loaded() {
    final doc = frame.contentDocument;
    if (doc == null || doc.body == null) return;
    // Safari runs no listeners in a frame without scripts. There the frame
    // keeps its own scrolling.
    var heard = false;
    doc.addEventListener('probe', ((web.Event _) => heard = true).toJS);
    doc.dispatchEvent(web.Event('probe'));
    _passesOn = heard;
    if (heard) _listen(doc);
    _measure();
    web.ResizeObserver(
      ((JSArray<JSObject> _, JSObject _) {
        if (frame.clientWidth != _width) _measure();
      }).toJS,
    ).observe(frame);
  }

  void _measure() {
    final doc = frame.contentDocument;
    final body = doc?.body;
    final root = doc?.documentElement;
    if (body == null || root == null || frame.clientWidth == 0) return;
    _width = frame.clientWidth;
    body.style.zoom = '1';
    // Wide mail shrinks to the screen, down to half its size.
    // The margins do not shrink, so it takes more than one step.
    var zoom = 1.0;
    for (var i = 0; i < 3 && root.scrollWidth > _width && zoom > 0.5; i++) {
      zoom = max(0.5, zoom * _width / (root.scrollWidth + 1));
      body.style.zoom = '$zoom';
    }
    // At no height, what sticks out is all of it.
    final before = frame.style.height;
    frame.style.height = '0px';
    var height = root.scrollHeight.toDouble();
    frame.style.height = before;
    if (root.scrollWidth > _width + 1) height += 16; // A scroll bar.
    onHeight(_passesOn ? height : min(height, 1400));
  }

  /// The frame shows everything, so what would scroll it scrolls the page.
  void _listen(web.Document doc) {
    (doc.documentElement! as web.HTMLElement).style.setProperty(
      'touch-action',
      'pan-x pinch-zoom',
    );
    void on(String type, void Function(JSObject e) f) => doc.addEventListener(
      type,
      f.toJS,
      web.AddEventListenerOptions(passive: false),
    );
    on('wheel', (o) {
      final e = o as web.WheelEvent;
      if (e.ctrlKey || e.deltaX.abs() > e.deltaY.abs()) return;
      e.preventDefault();
      final unit = switch (e.deltaMode) {
        1 => 32.0,
        2 => 600.0,
        _ => 1.0,
      };
      scroll()?.pointerScroll(e.deltaY * unit);
    });
    // The app's shortcuts go on working after a click in the mail. Keys held
    // with Ctrl, Alt or Cmd are the browser's.
    for (final type in const ['keydown', 'keyup']) {
      on(type, (o) {
        final e = o as web.KeyboardEvent;
        if (e.ctrlKey || e.metaKey || e.altKey || e.isComposing) return;
        web.window.dispatchEvent(
          web.KeyboardEvent(
            type,
            web.KeyboardEventInit(
              key: e.key,
              code: e.code,
              location: e.location,
              repeat: e.repeat,
              shiftKey: e.shiftKey,
              bubbles: true,
              cancelable: true,
            ),
          ),
        );
      });
    }
    on('pointerdown', (o) {
      final e = o as web.PointerEvent;
      if (e.pointerType == 'mouse') return;
      if (_pointer != null) return _end(cancel: true); // Two fingers.
      _pointer = e.pointerId;
      _lastY = e.screenY.toDouble();
      _speed = VelocityTracker.withKind(PointerDeviceKind.touch);
      _track(e);
    });
    on('pointermove', (o) {
      final e = o as web.PointerEvent;
      if (e.pointerId != _pointer) return;
      _track(e);
      final by = e.screenY - _lastY;
      if (_drag == null) {
        if (by.abs() < 8) return;
        _drag = scroll()?.drag(DragStartDetails(), () => _drag = null);
      }
      _lastY = e.screenY.toDouble();
      _drag?.update(
        DragUpdateDetails(
          globalPosition: Offset.zero,
          delta: Offset(0, by.toDouble()),
          primaryDelta: by.toDouble(),
        ),
      );
    });
    on('pointerup', (o) {
      if ((o as web.PointerEvent).pointerId == _pointer) _end();
    });
    on('pointercancel', (o) {
      if ((o as web.PointerEvent).pointerId == _pointer) _end(cancel: true);
    });
  }

  void _track(web.PointerEvent e) => _speed?.addPosition(
    Duration(microseconds: (e.timeStamp * 1000).round()),
    Offset(0, e.screenY.toDouble()),
  );

  void _end({bool cancel = false}) {
    final drag = _drag;
    final v = _speed?.getVelocity().pixelsPerSecond.dy ?? 0;
    _drag = null;
    _pointer = null;
    _speed = null;
    if (cancel) {
      drag?.cancel();
    } else {
      drag?.end(
        DragEndDetails(
          velocity: Velocity(pixelsPerSecond: Offset(0, v)),
          primaryVelocity: v,
        ),
      );
    }
  }
}
