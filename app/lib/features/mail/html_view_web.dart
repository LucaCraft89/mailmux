import 'dart:async';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';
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
  required double width,
  required void Function(double height) onHeight,
  required ScrollPosition? Function() scroll,
  ScrollPosition? Function()? aside,
  required void Function({required bool noWebKit}) onFailed,
}) {
  return HtmlElementView.fromTagName(
    key: ValueKey(document.hashCode),
    // Around the frame, for what the frame lets through.
    tagName: 'div',
    onElementCreated: (Object el) {
      final f = web.document.createElement('iframe') as web.HTMLIFrameElement;
      f.setAttribute(
        'sandbox',
        'allow-same-origin allow-popups allow-popups-to-escape-sandbox',
      );
      f.setAttribute('referrerpolicy', 'no-referrer');
      f.style.display = 'block';
      f.style.border = 'none';
      f.style.width = '100%';
      f.style.height = '100%';
      f.style.backgroundColor = background;
      final frame = _Frame(f, onHeight, scroll, aside);
      f.addEventListener('load', ((web.Event _) => frame.loaded()).toJS);
      f.srcdoc = document.toJS;
      (el as web.HTMLElement).append(f);
    },
  );
}

class _Frame {
  _Frame(this.frame, this.onHeight, this.scroll, this.aside);
  final web.HTMLIFrameElement frame;
  final void Function(double height) onHeight;
  final ScrollPosition? Function() scroll;

  /// Moves a view that is wider than the page sideways.
  final ScrollPosition? Function()? aside;

  int _width = 0;
  Drag? _drag;
  int? _pointer;
  bool _sideways = false;
  double _lastX = 0;
  double _lastY = 0;
  VelocityTracker? _speed;

  void loaded() {
    final doc = frame.contentDocument;
    if (doc == null || doc.body == null) return;
    // Safari runs no listeners in a frame without scripts.
    var heard = false;
    doc.addEventListener('probe', ((web.Event _) => heard = true).toJS);
    doc.dispatchEvent(web.Event('probe'));
    if (heard) {
      _listen(doc);
    } else {
      _listenOutside(doc);
    }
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
    if (root.hasAttribute('data-fit')) root.classList.add('fit');
    if (root.scrollWidth > _width) root.classList.remove('fit');
    // Wide mail shrinks to the screen, down to a third of its size.
    // The margins do not shrink, so it takes more than one step.
    var zoom = 1.0;
    for (var i = 0; i < 4 && root.scrollWidth > _width && zoom > 0.34; i++) {
      zoom = max(0.34, zoom * _width / (root.scrollWidth + 1));
      body.style.zoom = '$zoom';
    }
    // At no height, what sticks out is all of it.
    final before = frame.style.height;
    frame.style.height = '0px';
    var height = root.scrollHeight.toDouble();
    frame.style.height = before;
    if (root.scrollWidth > _width + 1) height += 16; // A scroll bar.
    onHeight(height);
  }

  /// The frame shows everything, so what would scroll it scrolls the page.
  void _listen(web.Document doc) {
    (doc.documentElement! as web.HTMLElement).style.setProperty(
      'touch-action',
      aside == null ? 'pan-x pinch-zoom' : 'pinch-zoom',
    );
    void on(String type, void Function(JSObject e) f) => doc.addEventListener(
      type,
      f.toJS,
      web.AddEventListenerOptions(passive: false),
    );
    on('wheel', (o) {
      final e = o as web.WheelEvent;
      final sideways = e.deltaX.abs() > e.deltaY.abs();
      if (e.ctrlKey || sideways && aside == null) return;
      e.preventDefault();
      final unit = switch (e.deltaMode) {
        1 => 32.0,
        2 => 600.0,
        _ => 1.0,
      };
      (sideways ? aside!() : scroll())?.pointerScroll(
        (sideways ? e.deltaX : e.deltaY) * unit,
      );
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
      _lastX = e.screenX.toDouble();
      _lastY = e.screenY.toDouble();
      _speed = VelocityTracker.withKind(PointerDeviceKind.touch);
      _track(e);
    });
    on('pointermove', (o) {
      final e = o as web.PointerEvent;
      if (e.pointerId != _pointer) return;
      _track(e);
      final x = e.screenX - _lastX, y = e.screenY - _lastY;
      if (_drag == null) {
        _sideways = aside != null && x.abs() > y.abs();
        if ((_sideways ? x : y).abs() < 8) return;
        final position = _sideways ? aside!() : scroll();
        _drag = position?.drag(DragStartDetails(), () => _drag = null);
      }
      _lastX = e.screenX.toDouble();
      _lastY = e.screenY.toDouble();
      final by = (_sideways ? x : y).toDouble();
      _drag?.update(
        DragUpdateDetails(
          globalPosition: Offset.zero,
          delta: _sideways ? Offset(by, 0) : Offset(0, by),
          primaryDelta: by,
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

  /// Where nothing in the frame can be heard, it lets go of the pointer: the
  /// page gets all of it and scrolls as everywhere else. Links and selected
  /// text are then looked up from out here.
  void _listenOutside(web.Document doc) {
    final outside = frame.parentElement as web.HTMLElement?;
    final view = frame.contentWindow;
    if (outside == null || view == null) return;
    frame.style.pointerEvents = 'none';
    final picked = view.getSelection();

    (double, double) at(web.MouseEvent e) {
      final box = frame.getBoundingClientRect();
      return (e.clientX - box.left, e.clientY - box.top);
    }

    String? link(web.MouseEvent e) {
      final (x, y) = at(e);
      final a = doc.elementFromPoint(x, y)?.closest('a[href]');
      final href = a?.getAttribute('href') ?? '';
      return RegExp(
            '^(https?|mailto|tel):',
            caseSensitive: false,
          ).hasMatch(href)
          ? href
          : null;
    }

    web.Range? caret(web.MouseEvent e) {
      final (x, y) = at(e);
      return doc.callMethod<web.Range?>(
        'caretRangeFromPoint'.toJS,
        x.toJS,
        y.toJS,
      );
    }

    void on(String type, void Function(web.PointerEvent e) f) =>
        outside.addEventListener(type, f.toJS);
    web.Range? from;
    on('pointerdown', (e) {
      picked?.removeAllRanges();
      from = e.pointerType == 'mouse' && e.button == 0 ? caret(e) : null;
    });
    on('pointermove', (e) {
      if (e.pointerType != 'mouse') return;
      if (e.buttons == 0) {
        outside.style.cursor = link(e) == null ? 'text' : 'pointer';
        return;
      }
      final start = from, end = caret(e);
      if (start == null || end == null) return;
      picked?.setBaseAndExtent(
        start.startContainer,
        start.startOffset,
        end.startContainer,
        end.startOffset,
      );
    });
    outside.addEventListener(
      'click',
      ((web.MouseEvent e) {
        if (picked != null && !picked.isCollapsed) return;
        final href = link(e);
        if (href == null) return;
        web.window.open(href, '_blank', 'noopener,noreferrer');
      }).toJS,
    );
    outside.addEventListener(
      'dblclick',
      ((web.MouseEvent e) {
        final word = caret(e);
        if (word == null || picked == null) return;
        picked.collapse(word.startContainer, word.startOffset);
        picked.modify('move', 'backward', 'word');
        picked.modify('extend', 'forward', 'word');
      }).toJS,
    );
    late final JSFunction copy;
    copy = ((web.KeyboardEvent e) {
      if (!frame.isConnected) {
        web.window.removeEventListener('keydown', copy);
        return;
      }
      final text = picked?.toString() ?? '';
      if (e.key.toLowerCase() != 'c' || !(e.metaKey || e.ctrlKey)) return;
      if (text.isNotEmpty) web.window.navigator.clipboard.writeText(text);
    }).toJS;
    web.window.addEventListener('keydown', copy);
  }

  void _track(web.PointerEvent e) => _speed?.addPosition(
    Duration(microseconds: (e.timeStamp * 1000).round()),
    Offset(e.screenX.toDouble(), e.screenY.toDouble()),
  );

  void _end({bool cancel = false}) {
    final drag = _drag;
    final speed = _speed?.getVelocity().pixelsPerSecond ?? Offset.zero;
    final v = _sideways ? speed.dx : speed.dy;
    _drag = null;
    _pointer = null;
    _speed = null;
    if (cancel) {
      drag?.cancel();
    } else {
      drag?.end(
        DragEndDetails(
          velocity: Velocity(
            pixelsPerSecond: _sideways ? Offset(v, 0) : Offset(0, v),
          ),
          primaryVelocity: v,
        ),
      );
    }
  }
}
