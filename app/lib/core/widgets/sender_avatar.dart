import 'dart:math' as math;
import 'dart:typed_data';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_color_utilities/material_color_utilities.dart'
    show Blend;
import 'package:material_ui/material_ui.dart';

import '../../features/auth/session_controller.dart';
import '../motion/motion.dart';

/// Sender pictures from the server, kept for the session, by address and
/// whether brand pictures are allowed. Null (or an error) means the letter
/// circle.
final avatarProvider =
    FutureProvider.family<Uint8List?, ({String email, bool verified})>((
      ref,
      key,
    ) async {
      ref.keepAlive();
      return ref.read(apiProvider).avatar(key.email, verified: key.verified);
    });

/// Hues the letter circles are drawn from; each becomes a tonal pair from
/// the current theme brightness, so they sit well in light and dark.
const _hues = <int>[
  0xFFE53935, 0xFFD81B60, 0xFF8E24AA, 0xFF5E35B1, 0xFF3949AB, 0xFF1E88E5, //
  0xFF00897B, 0xFF43A047, 0xFF7CB342, 0xFFF9A825, 0xFFFB8C00, 0xFF6D4C41,
];

final _pairs = <(int, Brightness), (Color, Color)>{};

/// Background and letter colour for [address]: the same on every client.
(Color, Color) letterColors(String address, Brightness b) {
  var h = 0;
  for (final c in address.toLowerCase().codeUnits) {
    h = (h * 31 + c) & 0x7fffffff;
  }
  final seed = _hues[h % _hues.length];
  return _pairs.putIfAbsent((seed, b), () {
    final s = ColorScheme.fromSeed(seedColor: Color(seed), brightness: b);
    return (s.primaryContainer, s.onPrimaryContainer);
  });
}

/// First letter of the name, else of the address.
String initialOf(String name, String address) {
  for (final s in [name.trim(), address.trim()]) {
    if (s.isEmpty) continue;
    final first = Characters(s).first;
    if (RegExp(r'[^\W_]', unicode: true).hasMatch(first)) {
      return first.toUpperCase();
    }
  }
  return '?';
}

/// A shape of the Material library in the tone of [color].
typedef AvatarShape = ({Color color, RoundedPolygon shape});

final _tones = <(int, int, Brightness), (Color, Color)>{};

/// Container and content colour for [color], drawn toward the theme.
(Color, Color) avatarTones(ColorScheme cs, Color color) {
  final key = (color.toARGB32(), cs.primary.toARGB32(), cs.brightness);
  if (_tones.length > 200) _tones.clear();
  return _tones[key] ??= () {
    final s = ColorScheme.fromSeed(
      seedColor: Color(Blend.harmonize(key.$1, key.$2)),
      brightness: cs.brightness,
    );
    // The container of light themes is too pale next to a tinted row.
    return (
      cs.brightness == Brightness.dark ? s.primaryContainer : s.inversePrimary,
      s.onPrimaryContainer,
    );
  }();
}

/// A sender's picture: a letter circle, replaced by the server's picture
/// (brand logo, Gravatar or site icon) when there is one. When [selected] it
/// flips over to a check mark. [badge] is the account colour, shown as a
/// small dot on the corner in views that mix accounts. [shape] says the same
/// with the outline: a letter fills it, a picture sits on it.
class SenderAvatar extends ConsumerWidget {
  const SenderAvatar({
    super.key,
    required this.address,
    this.name = '',
    this.verified = false,
    this.size = 40,
    this.selected = false,
    this.badge,
    this.badgeBorder,
    this.shape,
  });

  final String address;
  final String name;

  /// The sender passed DMARC, so a brand logo or site icon may be shown.
  final bool verified;
  final double size;
  final bool selected;
  final Color? badge;

  /// Ring around the badge: the colour behind the avatar.
  final Color? badgeBorder;
  final AvatarShape? shape;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final cs = Theme.of(context).colorScheme;
    final addr = address.trim().toLowerCase();
    final image = addr.isEmpty
        ? null
        : ref.watch(avatarProvider((email: addr, verified: verified))).value;
    final shape = this.shape;
    final (bg, fg) = shape != null
        ? avatarTones(cs, shape.color)
        : letterColors(addr, Theme.of(context).brightness);
    // Shapes look smaller than a circle of their size, but for the square.
    final grow = shape == null || shape.shape == MaterialShapes.square
        ? 0.0
        : size * 0.15;
    Widget outlined(Color color, Widget child) => shape == null
        ? child
        : OverflowBox(
            maxWidth: size + grow,
            maxHeight: size + grow,
            child: Container(
              width: size + grow,
              height: size + grow,
              alignment: Alignment.center,
              decoration: ShapeDecoration(
                color: color,
                shape: MaterialShapeBorder(shape: shape.shape),
              ),
              child: child,
            ),
          );
    final inner = shape == null || image == null ? size : size * 0.75;
    final letter = Container(
      key: const ValueKey('letter'),
      color: bg,
      alignment: Alignment.center,
      child: Text(
        initialOf(name, addr),
        style: TextStyle(
          color: fg,
          fontSize: size * 0.42,
          fontWeight: FontWeight.w600,
          height: 1,
        ),
      ),
    );
    final picture = ClipOval(
      child: SizedBox.square(
        dimension: inner,
        child: AnimatedSwitcher(
          duration: Durations.medium2,
          child: image == null
              ? letter
              : Container(
                  key: const ValueKey('picture'),
                  // Logos are drawn for light backgrounds.
                  color: Colors.white,
                  child: Image.memory(
                    image,
                    fit: BoxFit.cover,
                    filterQuality: FilterQuality.medium,
                    gaplessPlayback: true,
                    errorBuilder: (_, _, _) => letter,
                  ),
                ),
        ),
      ),
    );
    final front = SizedBox.square(
      dimension: size,
      child: outlined(bg, picture),
    );
    final check = Icon(Icons.check, color: cs.onPrimary, size: size * 0.55);
    final back = SizedBox.square(
      dimension: size,
      child: shape != null
          ? outlined(cs.primary, check)
          : DecoratedBox(
              decoration: BoxDecoration(
                color: cs.primary,
                shape: BoxShape.circle,
              ),
              child: check,
            ),
    );
    return SizedBox.square(
      dimension: size,
      child: Stack(
        clipBehavior: Clip.none,
        children: [
          SpringBuilder(
            target: selected ? 1 : 0,
            builder: (context, t, _) {
              final flipped = t > 0.5;
              return Transform(
                alignment: Alignment.center,
                transform: Matrix4.identity()
                  ..setEntry(3, 2, 0.002)
                  ..rotateY(t * math.pi),
                child: flipped
                    ? Transform(
                        alignment: Alignment.center,
                        transform: Matrix4.rotationY(math.pi),
                        child: back,
                      )
                    : front,
              );
            },
          ),
          if (badge != null)
            Positioned(
              right: -2,
              bottom: -2,
              child: Container(
                width: size * 0.36,
                height: size * 0.36,
                decoration: BoxDecoration(
                  color: badge,
                  shape: BoxShape.circle,
                  border: Border.all(
                    color: badgeBorder ?? cs.surface,
                    width: 2,
                  ),
                ),
              ),
            ),
        ],
      ),
    );
  }
}
