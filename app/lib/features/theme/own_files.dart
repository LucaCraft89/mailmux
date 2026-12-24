import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:file_picker/file_picker.dart';
import 'package:flutter/services.dart' show FontLoader;
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../auth/session_controller.dart';
import 'theme_controller.dart';

/// A file for the theme from the device: its name and content.
typedef ThemeFilePick = Future<(String, Uint8List)?> Function({
  required bool font,
});

final themeFilePickerProvider = Provider<ThemeFilePick>((ref) => _pick);

Future<(String, Uint8List)?> _pick({required bool font}) async {
  final files = await FilePicker.pickFiles(
    type: font ? FileType.custom : FileType.image,
    allowedExtensions: font ? const ['ttf', 'otf'] : null,
  );
  final f = files.firstOrNull;
  return f == null ? null : (f.name, await f.xFile.readAsBytes());
}

final _signedIn = Provider<bool>(
  (ref) =>
      ref.watch(sessionProvider.select((s) => s.phase)) ==
      SessionPhase.loggedIn,
);

/// Families loaded since the app started; they cannot be unloaded.
final _loaded = <String>{};

/// Makes a font usable and returns the name to use it by, or null if the
/// file is no font this device can show.
Future<String?> loadFont(String hash, Uint8List bytes) async {
  final family = 'own-$hash';
  if (_loaded.contains(family)) return family;
  try {
    final loader = FontLoader(family)
      ..addFont(Future.value(ByteData.sublistView(bytes)));
    await loader.load();
  } catch (_) {
    return null;
  }
  _loaded.add(family);
  return family;
}

/// The user's own font once it is loaded, else null.
final ownFontProvider = FutureProvider<String?>((ref) async {
  final hash = ref.watch(themeSettingsProvider.select((t) => t.font));
  if (hash == null || !ref.watch(_signedIn)) return null;
  if (_loaded.contains('own-$hash')) return 'own-$hash';
  try {
    return await loadFont(
      hash,
      await ref.watch(apiProvider).themeFile('font', hash),
    );
  } on NotFoundException {
    return null;
  }
});

/// The user's own picture, with its darkest and lightest parts: what text
/// over it has to stand out from.
class Backdrop {
  const Backdrop(this.image, this.darkest, this.lightest);
  final ImageProvider image;
  final Color darkest;
  final Color lightest;

  static Future<Backdrop> read(Uint8List bytes) async {
    // Small: a part as large as a few letters counts, not single dots.
    final codec = await ui.instantiateImageCodec(bytes, targetWidth: 64);
    final img = (await codec.getNextFrame()).image;
    final px = (await img.toByteData())!;
    img.dispose();
    codec.dispose();
    var dark = Colors.white;
    var light = Colors.black;
    for (var i = 0; i + 3 < px.lengthInBytes; i += 4) {
      final c = Color.fromARGB(
        255,
        px.getUint8(i),
        px.getUint8(i + 1),
        px.getUint8(i + 2),
      );
      final l = c.computeLuminance();
      if (l < dark.computeLuminance()) dark = c;
      if (l > light.computeLuminance()) light = c;
    }
    return Backdrop(MemoryImage(bytes), dark, light);
  }

  /// How much of [over] has to cover the picture for the usual text colours
  /// to stay readable, at least [wanted].
  double cover(ColorScheme cs, Color over, double wanted) {
    double least(double a) => [
      for (final px in [darkest, lightest])
        for (final text in [cs.onSurface, cs.onSurfaceVariant, cs.primary])
          contrastOf(text, Color.alphaBlend(over.withValues(alpha: a), px)) /
              // No more than the theme has without a picture.
              (contrastOf(text, over) * 0.95).clamp(1, 4.5),
    ].reduce((a, b) => a < b ? a : b);
    var a = wanted;
    while (a < 1 && least(a) < 1) {
      a += 0.02;
    }
    return a > 1 ? 1 : a;
  }
}

/// WCAG contrast ratio.
double contrastOf(Color a, Color b) {
  final (x, y) = (a.computeLuminance(), b.computeLuminance());
  return ((x > y ? x : y) + 0.05) / ((x > y ? y : x) + 0.05);
}

final backdropProvider = FutureProvider<Backdrop?>((ref) async {
  final hash = ref.watch(themeSettingsProvider.select((t) => t.background));
  if (hash == null || !ref.watch(_signedIn)) return null;
  final Uint8List bytes;
  try {
    bytes = await ref.watch(apiProvider).themeFile('background', hash);
  } on NotFoundException {
    return null;
  }
  try {
    return await Backdrop.read(bytes);
  } catch (_) {
    return null; // not a picture this device can show
  }
});

/// The user's picture behind the mail list and the navigation, covered as
/// far as the text needs it. [builder] gets the colour for a pane on top.
class BackdropArea extends ConsumerWidget {
  const BackdropArea({super.key, required this.base, required this.builder});

  /// What the area is without a picture.
  final Color base;
  final Widget Function(BuildContext context, Color pane) builder;

  /// Whether a picture is behind here: rows then leave their pane visible.
  static bool isBehind(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<_Behind>()?.on ?? false;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final cs = Theme.of(context).colorScheme;
    final b = ref.watch(backdropProvider).value;
    final wanted = ref.watch(
      themeSettingsProvider.select((t) => t.backdrop.cover),
    );
    // Panes cover more than what is around them, both layers counted.
    final around = b?.cover(cs, base, wanted - 0.15) ?? 1;
    final pane = b?.cover(cs, cs.surface, wanted) ?? 1;
    final onTop = b == null || around >= 1
        ? 1.0
        : pane <= around
        ? 0.0
        : 1 - (1 - pane) / (1 - around);
    return Stack(
      fit: StackFit.expand,
      children: [
        // Always two layers, so that what is on top keeps its state.
        ExcludeSemantics(
          child: b == null
              ? ColoredBox(color: base)
              : Image(
                  key: const Key('backdrop'),
                  image: b.image,
                  fit: BoxFit.cover,
                  gaplessPlayback: true,
                  color: base.withValues(alpha: around),
                  colorBlendMode: BlendMode.srcOver,
                ),
        ),
        _Behind(
          on: b != null,
          child: Builder(
            builder: (context) =>
                builder(context, cs.surface.withValues(alpha: onTop)),
          ),
        ),
      ],
    );
  }
}

class _Behind extends InheritedWidget {
  const _Behind({required this.on, required super.child});
  final bool on;

  @override
  bool updateShouldNotify(_Behind old) => on != old.on;
}
