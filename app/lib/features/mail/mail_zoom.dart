import 'dart:async';
import 'dart:math';

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/haptics.dart';
import '../../l10n/l10n.dart';

/// Lets two fingers, a trackpad or Ctrl and the wheel make its child bigger
/// and smaller. A label says how big it is, and when it is back at its own
/// size, where it stops for a moment.
class MailZoom extends ConsumerStatefulWidget {
  const MailZoom({
    super.key,
    required this.builder,
    this.min = 0.5,
    this.max = 4,
    this.sideways,
    this.reflows = false,
  });

  /// [busy] while the size still changes.
  final Widget Function(
    BuildContext context,
    double zoom, {
    required bool busy,
    required ZoomHandle handle,
  })
  builder;
  final double min;
  final double max;

  /// Moves what is wider than the page.
  final ScrollController? sideways;

  /// Text that finds new line breaks, instead of getting wider.
  final bool reflows;

  @override
  ConsumerState<MailZoom> createState() => _MailZoomState();
}

/// For a view that sees the fingers itself. Places are global.
abstract interface class ZoomHandle {
  void pinchStart(Offset at);

  /// [scale] since the start.
  void pinchUpdate(double scale, Offset at);
  void pinchEnd();

  /// One step of many, without a start or an end.
  void zoomBy(double factor, Offset at);
}

class _MailZoomState extends ConsumerState<MailZoom> implements ZoomHandle {
  double _zoom = 1;

  /// What the fingers ask for: 1 pulls a little.
  double _asked = 1;
  double _from = 1;
  bool _busy = false;
  Offset _at = Offset.zero;
  Timer? _still;

  final _fingers = <int, Offset>{};
  double? _apart;

  OverlayEntry? _label;
  final _shown = ValueNotifier<double?>(null);
  Timer? _gone;

  @override
  void dispose() {
    if (_fingers.isNotEmpty) {
      GestureBinding.instance.pointerRouter.removeGlobalRoute(_anywhere);
    }
    _still?.cancel();
    _gone?.cancel();
    _label?.remove();
    _label?.dispose();
    _shown.dispose();
    super.dispose();
  }

  @override
  void pinchStart(Offset at) {
    if (!mounted) return;
    _still?.cancel();
    _from = _asked = _zoom;
    _at = at;
    // The page may be scrolling since the first finger moved.
    Scrollable.maybeOf(context)?.position.hold(() {});
    setState(() => _busy = true);
  }

  @override
  void pinchUpdate(double scale, Offset at) {
    if (!mounted || !_busy) return;
    _asked = (_from * scale).clamp(widget.min, widget.max);
    final to = (_asked - 1).abs() < 0.06 ? 1.0 : _asked;
    if (to == 1 && _zoom != 1) Haptics.tick(ref);
    _move(to, at);
    _say(to);
  }

  @override
  void pinchEnd() {
    if (!mounted || !_busy) return;
    setState(() => _busy = false);
    _gone?.cancel();
    _gone = Timer(const Duration(milliseconds: 900), () => _shown.value = null);
  }

  @override
  void zoomBy(double factor, Offset at) {
    if (!mounted) return;
    if (!_busy) {
      // Goes on from where the last steps led, also out of the pull of 1.
      final asked = _asked;
      pinchStart(at);
      if ((asked - _zoom).abs() < 0.06) _asked = asked;
    }
    _from = _asked;
    pinchUpdate(factor, at);
    _still?.cancel();
    _still = Timer(const Duration(milliseconds: 250), pinchEnd);
  }

  /// What is below the fingers stays there.
  void _move(double to, Offset at) {
    final box = context.findRenderObject() as RenderBox?;
    final page = Scrollable.maybeOf(context)?.position;
    final by = to / _zoom;
    if (box != null && box.hasSize) {
      final p = box.globalToLocal(at);
      final moved = _at - at;
      final down = p.dy * ((widget.reflows ? by * by : by) - 1) + moved.dy;
      if (page != null && down.abs() > 0.01) {
        page.jumpTo(max(page.minScrollExtent, page.pixels + down));
      }
      final side = widget.sideways;
      if (side != null && side.hasClients) {
        final x = (side.offset + p.dx) * by - p.dx + moved.dx;
        side.jumpTo(max(0, x));
      }
    }
    _at = at;
    if (to != _zoom) setState(() => _zoom = to);
  }

  void _say(double zoom) {
    _gone?.cancel();
    if (_label == null) {
      final over = Overlay.of(context, rootOverlay: true);
      // Above the mail, which may be only a part of the window.
      final box = context.findRenderObject()! as RenderBox;
      final page = over.context.findRenderObject()! as RenderBox;
      final left = box.localToGlobal(Offset.zero, ancestor: page).dx;
      final sides = EdgeInsets.only(
        left: max(0, left),
        right: max(0, page.size.width - left - box.size.width),
      );
      final entry = _label = OverlayEntry(
        builder: (_) => _Label(_shown, sides),
      );
      over.insert(entry);
    }
    _shown.value = zoom;
  }

  void _down(PointerDownEvent e) {
    if (e.kind != PointerDeviceKind.touch || _fingers.containsKey(e.pointer)) {
      return;
    }
    // Once the first finger scrolls the page, a second one does not get to
    // what is in it.
    if (_fingers.isEmpty) {
      GestureBinding.instance.pointerRouter.addGlobalRoute(_anywhere);
    }
    _fingers[e.pointer] = e.position;
    if (_fingers.length != 2) return;
    _apart = max(1, _spread);
    pinchStart(_middle);
  }

  void _anywhere(PointerEvent e) {
    if (e is PointerDownEvent) {
      _down(e);
    } else if (!_fingers.containsKey(e.pointer)) {
      return;
    } else if (e is PointerMoveEvent) {
      _fingers[e.pointer] = e.position;
      if (_apart case final apart?) pinchUpdate(_spread / apart, _middle);
    } else if (e is PointerUpEvent || e is PointerCancelEvent) {
      _fingers.remove(e.pointer);
      if (_fingers.isEmpty) {
        GestureBinding.instance.pointerRouter.removeGlobalRoute(_anywhere);
      }
      if (_fingers.length < 2 && _apart != null) {
        _apart = null;
        pinchEnd();
      }
    }
  }

  double get _spread =>
      (_fingers.values.first - _fingers.values.elementAt(1)).distance;
  Offset get _middle =>
      (_fingers.values.first + _fingers.values.elementAt(1)) / 2;

  void _signal(PointerSignalEvent e) {
    final double by;
    if (e is PointerScaleEvent) {
      by = e.scale;
    } else if (e is PointerScrollEvent &&
        HardwareKeyboard.instance.isControlPressed) {
      by = exp(-e.scrollDelta.dy.clamp(-60, 60) / 400);
    } else {
      return;
    }
    GestureBinding.instance.pointerSignalResolver.register(
      e,
      (_) => zoomBy(by, e.position),
    );
  }

  @override
  Widget build(BuildContext context) => RawGestureDetector(
    gestures: {
      _TwoFingers: GestureRecognizerFactoryWithHandlers<_TwoFingers>(
        () => _TwoFingers(() => _fingers.length),
        (_) {},
      ),
    },
    child: Listener(
      onPointerDown: _down,
      onPointerSignal: _signal,
      onPointerPanZoomStart: (e) => _pan = 1,
      onPointerPanZoomUpdate: (e) {
        // A trackpad scrolls and pinches with the same two fingers.
        if (_pan == 1 && (e.scale - 1).abs() < 0.04) return;
        zoomBy(e.scale / _pan, e.position);
        _pan = e.scale;
      },
      child: widget.builder(context, _zoom, busy: _busy, handle: this),
    ),
  );

  double _pan = 1;
}

/// Takes the fingers from the page as soon as there are two.
class _TwoFingers extends OneSequenceGestureRecognizer {
  _TwoFingers(this.fingers)
    : super(supportedDevices: const {PointerDeviceKind.touch});
  final int Function() fingers;

  @override
  void addAllowedPointer(PointerDownEvent event) {
    super.addAllowedPointer(event);
    if (fingers() > 1) resolve(GestureDisposition.accepted);
  }

  @override
  void handleEvent(PointerEvent event) =>
      stopTrackingIfPointerNoLongerDown(event);

  @override
  void rejectGesture(int pointer) {
    super.rejectGesture(pointer);
    stopTrackingPointer(pointer);
  }

  @override
  void didStopTrackingLastPointer(int pointer) =>
      resolve(GestureDisposition.rejected);

  @override
  String get debugDescription => 'two fingers';
}

class _Label extends StatelessWidget {
  const _Label(this.zoom, this.sides);
  final ValueNotifier<double?> zoom;
  final EdgeInsets sides;

  @override
  Widget build(BuildContext context) => IgnorePointer(
    child: SafeArea(
      child: Align(
        alignment: Alignment.topCenter,
        child: Padding(
          padding: sides.copyWith(top: 76),
          child: ValueListenableBuilder(
            valueListenable: zoom,
            builder: (context, z, _) {
              final cs = Theme.of(context).colorScheme;
              final home = z == 1;
              return AnimatedOpacity(
                opacity: z == null ? 0 : 1,
                duration: Durations.short4,
                child: z == null
                    ? const SizedBox.shrink()
                    : Material(
                        key: const Key('mail.zoom'),
                        color: home ? cs.primary : cs.inverseSurface,
                        shape: const StadiumBorder(),
                        elevation: 3,
                        child: Padding(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 16,
                            vertical: 8,
                          ),
                          child: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              Icon(
                                home ? Icons.check : Icons.zoom_in,
                                size: 18,
                                color: home
                                    ? cs.onPrimary
                                    : cs.onInverseSurface,
                              ),
                              const SizedBox(width: 8),
                              Text(
                                home
                                    ? context.l10n.zoomDefault
                                    : context.l10n.zoomPercent(
                                        (z * 100).round(),
                                      ),
                                style: Theme.of(context).textTheme.labelLarge
                                    ?.copyWith(
                                      color: home
                                          ? cs.onPrimary
                                          : cs.onInverseSurface,
                                    ),
                              ),
                            ],
                          ),
                        ),
                      ),
              );
            },
          ),
        ),
      ),
    ),
  );
}
