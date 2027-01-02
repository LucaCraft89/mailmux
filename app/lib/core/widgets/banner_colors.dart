import 'package:material_ui/material_ui.dart';

/// A banner whose buttons can be read on its background: the primary color of
/// the theme, such as green, is hard to see on red.
class BannerColors extends StatelessWidget {
  const BannerColors({super.key, required this.banner});
  final MaterialBanner banner;

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final back = banner.backgroundColor;
    final on = back == cs.errorContainer
        ? cs.onErrorContainer
        : back == cs.tertiaryContainer
        ? cs.onTertiaryContainer
        : null;
    if (on == null) return banner;
    return TextButtonTheme(
      data: TextButtonThemeData(
        style: TextButton.styleFrom(foregroundColor: on),
      ),
      child: FilledButtonTheme(
        data: FilledButtonThemeData(
          style: FilledButton.styleFrom(
            backgroundColor: on,
            foregroundColor: back,
          ),
        ),
        child: banner,
      ),
    );
  }
}
