import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../../core/motion/motion.dart';
import '../../l10n/l10n.dart';
import 'compose_draft.dart';
import 'compose_screen.dart';
import '../theme/theme_settings.dart';

enum ComposerMode { normal, minimized, fullscreen }

class _Window {
  _Window(this.id, this.draft);
  final int id;
  final ComposeDraft draft;
  final key = GlobalKey();
  late final title = ValueNotifier<String>(draft.subject.trim());
  final closed = Completer<void>();
  ComposerMode mode = ComposerMode.normal;
}

/// Hosts Gmail-style compose windows over [child]: docked at the bottom
/// right, minimizable to their title bar, expandable to a large centered
/// panel. Wide layouts only; phones push the full-screen composer.
class ComposerWindows extends StatefulWidget {
  const ComposerWindows({super.key, required this.child});
  final Widget child;

  static const maxOpen = 3;

  /// The host above [context], if any.
  static ComposerWindowsState? maybeOf(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<_HostScope>()?.state;

  @override
  State<ComposerWindows> createState() => ComposerWindowsState();
}

class ComposerWindowsState extends State<ComposerWindows> {
  final _windows = <_Window>[];
  var _next = 0;

  /// Opens [draft] in a window (or brings back the one already editing that
  /// draft). Completes when the window closes.
  Future<void> open(ComposeDraft draft) {
    final id = draft.draftId;
    if (id != null) {
      for (final w in _windows) {
        if (w.draft.draftId == id) {
          setState(() => w.mode = ComposerMode.normal);
          return w.closed.future;
        }
      }
    }
    final w = _Window(_next++, draft);
    setState(() {
      // Too many open: tuck the oldest expanded ones away.
      final open = _windows.where((x) => x.mode != ComposerMode.minimized);
      if (open.length >= ComposerWindows.maxOpen - 1) {
        open.first.mode = ComposerMode.minimized;
      }
      for (final x in _windows) {
        if (x.mode == ComposerMode.fullscreen) x.mode = ComposerMode.normal;
      }
      _windows.add(w);
    });
    return w.closed.future;
  }

  void _close(_Window w) {
    setState(() => _windows.remove(w));
    if (!w.closed.isCompleted) w.closed.complete();
  }

  void _setMode(_Window w, ComposerMode m) {
    setState(() {
      if (m == ComposerMode.fullscreen) {
        for (final x in _windows) {
          if (x != w && x.mode == ComposerMode.fullscreen) {
            x.mode = ComposerMode.normal;
          }
        }
      }
      w.mode = m;
    });
  }

  @override
  void dispose() {
    for (final w in _windows) {
      if (!w.closed.isCompleted) w.closed.complete();
      w.title.dispose();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final size = MediaQuery.sizeOf(context);
    final fast = reduceMotion(context);
    const gap = 12.0;
    const minimizedWidth = 300.0;
    const normalWidth = 560.0;
    const headerHeight = 48.0;
    final normalHeight = (size.height * 0.78).clamp(360.0, 700.0);
    final full = _windows
        .where((w) => w.mode == ComposerMode.fullscreen)
        .firstOrNull;

    // Docked windows line up from the right edge, newest rightmost.
    var right = 16.0;
    final rects = <_Window, Rect>{};
    for (final w in _windows.reversed) {
      if (w.mode == ComposerMode.fullscreen) {
        final width = (size.width - 96).clamp(0.0, 1100.0);
        final height = size.height - 96;
        rects[w] = Rect.fromLTWH(
          (size.width - width) / 2,
          (size.height - height) / 2,
          width,
          height,
        );
        continue;
      }
      final width = w.mode == ComposerMode.minimized
          ? minimizedWidth
          : normalWidth;
      final height = w.mode == ComposerMode.minimized
          ? headerHeight
          : normalHeight;
      rects[w] = Rect.fromLTWH(
        size.width - right - width,
        size.height - height,
        width,
        height,
      );
      right += width + gap;
    }

    return _HostScope(
      state: this,
      child: Stack(
        children: [
          widget.child,
          if (full != null)
            Positioned.fill(
              // What is behind cannot be used now, by a screen reader either.
              child: BlockSemantics(
                child: GestureDetector(
                  key: const Key('composer.scrim'),
                  excludeFromSemantics: true,
                  onTap: () => _setMode(full, ComposerMode.normal),
                  child: const ColoredBox(color: Colors.black38),
                ),
              ),
            ),
          for (final w in _windows)
            AnimatedPositioned.fromRect(
              key: ValueKey(w.id),
              rect: rects[w]!,
              duration: fast ? Duration.zero : Durations.medium4,
              curve: Easing.emphasizedDecelerate,
              child: _WindowFrame(
                window: w,
                onMode: (m) => _setMode(w, m),
                onClose: () => _close(w),
              ),
            ),
        ],
      ),
    );
  }
}

class _HostScope extends InheritedWidget {
  const _HostScope({required this.state, required super.child});
  final ComposerWindowsState state;

  @override
  bool updateShouldNotify(_HostScope old) => old.state != state;
}

class _WindowFrame extends StatelessWidget {
  const _WindowFrame({
    required this.window,
    required this.onMode,
    required this.onClose,
  });
  final _Window window;
  final ValueChanged<ComposerMode> onMode;
  final VoidCallback onClose;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final mode = window.mode;
    final minimized = mode == ComposerMode.minimized;
    final radius = mode == ComposerMode.fullscreen
        ? Corners.of(context, 28)
        : Corners.of(
            context,
            16,
          ).copyWith(bottomLeft: Radius.zero, bottomRight: Radius.zero);
    return Material(
      key: Key('composer.window.${window.id}'),
      elevation: 6,
      color: cs.surfaceContainerLow,
      clipBehavior: Clip.antiAlias,
      borderRadius: radius,
      child: Column(
        children: [
          Material(
            color: cs.surfaceContainerHighest,
            child: InkWell(
              onTap: () => onMode(
                minimized ? ComposerMode.normal : ComposerMode.minimized,
              ),
              child: SizedBox(
                height: 48,
                child: Row(
                  children: [
                    const SizedBox(width: 16),
                    Expanded(
                      child: ValueListenableBuilder(
                        valueListenable: window.title,
                        builder: (context, t, _) => Text(
                          t.isEmpty
                              ? (window.draft.isForward
                                    ? l.forward
                                    : window.draft.inReplyToMessage != null
                                    ? l.reply
                                    : l.newMessage)
                              : t,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: Theme.of(context).textTheme.titleSmall,
                        ),
                      ),
                    ),
                    MotionIconButton(
                      key: Key('composer.minimize.${window.id}'),
                      tooltip: minimized ? l.restore : l.minimize,
                      icon: minimized ? Icons.expand_less : Icons.minimize,
                      onPressed: () => onMode(
                        minimized
                            ? ComposerMode.normal
                            : ComposerMode.minimized,
                      ),
                    ),
                    MotionIconButton(
                      key: Key('composer.fullscreen.${window.id}'),
                      tooltip: mode == ComposerMode.fullscreen
                          ? l.exitFullScreen
                          : l.fullScreen,
                      icon: mode == ComposerMode.fullscreen
                          ? Icons.close_fullscreen
                          : Icons.open_in_full,
                      onPressed: () => onMode(
                        mode == ComposerMode.fullscreen
                            ? ComposerMode.normal
                            : ComposerMode.fullscreen,
                      ),
                    ),
                    MotionIconButton(
                      key: Key('composer.close.${window.id}'),
                      tooltip: l.saveAndClose,
                      icon: Icons.close,
                      onPressed: onClose,
                    ),
                    const SizedBox(width: 4),
                  ],
                ),
              ),
            ),
          ),
          Expanded(
            child: Offstage(
              offstage: minimized,
              // Its own scope, so the composer's autofocus wins over the
              // Compose button that opened it.
              child: FocusScope(
                child: ComposeScreen(
                  key: window.key,
                  draft: window.draft,
                  embedded: true,
                  title: window.title,
                  onClose: onClose,
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}
