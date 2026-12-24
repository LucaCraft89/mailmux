import 'package:material_ui/material_ui.dart';

enum AppDensity { comfortable, standard, compact }

/// How the seed colour becomes a palette.
enum AppPalette {
  balanced(DynamicSchemeVariant.tonalSpot),
  vivid(DynamicSchemeVariant.vibrant),
  exact(DynamicSchemeVariant.fidelity),
  playful(DynamicSchemeVariant.expressive),
  soft(DynamicSchemeVariant.neutral),
  grey(DynamicSchemeVariant.monochrome);

  const AppPalette(this.variant);
  final DynamicSchemeVariant variant;
}

enum AppContrast {
  standard(0),
  medium(0.5),
  high(1);

  const AppContrast(this.level);
  final double level;
}

enum AppTextSize {
  small(0.9),
  standard(1),
  large(1.15),
  largest(1.3);

  const AppTextSize(this.factor);
  final double factor;
}

T _named<T extends Enum>(List<T> values, Object? name, T or) =>
    values.firstWhere((v) => v.name == name, orElse: () => or);

String hexOf(int argb) =>
    '#${(argb & 0xFFFFFF).toRadixString(16).padLeft(6, '0')}';

/// `#rrggbb`, with or without the `#`.
int? parseHex(String s) {
  final t = s.trim().replaceFirst('#', '');
  if (!RegExp(r'^[0-9a-fA-F]{6}$').hasMatch(t)) return null;
  return 0xFF000000 | int.parse(t, radix: 16);
}

/// Per-user appearance settings. Shaped as a flat, versioned JSON document so
/// it can later be stored on the server (PLAN.md: "themes and settings are
/// stored on the server per user and sync to every client") with
/// [updatedAt] used for last-writer-wins merging against device overrides.
@immutable
class ThemeSettings {
  const ThemeSettings({
    this.seedColor = defaultSeed,
    this.themeMode = ThemeMode.system,
    this.density = AppDensity.standard,
    this.expressive = true,
    this.palette = AppPalette.balanced,
    this.contrast = AppContrast.standard,
    this.black = false,
    this.textSize = AppTextSize.standard,
    this.updatedAt,
  });

  static const int defaultSeed = 0xFF3F51B5;
  static const int schemaVersion = 1;

  /// ARGB seed for `ColorScheme.fromSeed`.
  final int seedColor;
  final ThemeMode themeMode;
  final AppDensity density;

  /// Opt into Material 3 Expressive component variants and typography.
  final bool expressive;
  final AppPalette palette;
  final AppContrast contrast;

  /// Black instead of dark grey behind everything in the dark theme.
  final bool black;

  /// On top of the device's own text size.
  final AppTextSize textSize;
  final DateTime? updatedAt;

  ThemeSettings copyWith({
    int? seedColor,
    ThemeMode? themeMode,
    AppDensity? density,
    bool? expressive,
    AppPalette? palette,
    AppContrast? contrast,
    bool? black,
    AppTextSize? textSize,
  }) => ThemeSettings(
    seedColor: seedColor ?? this.seedColor,
    themeMode: themeMode ?? this.themeMode,
    density: density ?? this.density,
    expressive: expressive ?? this.expressive,
    palette: palette ?? this.palette,
    contrast: contrast ?? this.contrast,
    black: black ?? this.black,
    textSize: textSize ?? this.textSize,
    updatedAt: DateTime.now().toUtc(),
  );

  Map<String, dynamic> toJson() => {
    'version': schemaVersion,
    'seed_color': hexOf(seedColor),
    'theme_mode': themeMode.name,
    'density': density.name,
    'expressive': expressive,
    'palette': palette.name,
    'contrast': contrast.name,
    'black': black,
    'text_size': textSize.name,
    if (updatedAt != null) 'updated_at': updatedAt!.toIso8601String(),
  };

  factory ThemeSettings.fromJson(Map<String, dynamic> j) {
    final s = j['seed_color'];
    return ThemeSettings(
      seedColor: (s is String ? parseHex(s) : null) ?? defaultSeed,
      themeMode: _named(ThemeMode.values, j['theme_mode'], ThemeMode.system),
      density: _named(AppDensity.values, j['density'], AppDensity.standard),
      expressive: j['expressive'] is bool ? j['expressive'] as bool : true,
      palette: _named(AppPalette.values, j['palette'], AppPalette.balanced),
      contrast: _named(AppContrast.values, j['contrast'], AppContrast.standard),
      black: j['black'] == true,
      textSize: _named(
        AppTextSize.values,
        j['text_size'],
        AppTextSize.standard,
      ),
      updatedAt: j['updated_at'] is String
          ? DateTime.tryParse(j['updated_at'] as String)
          : null,
    );
  }

  /// The colours as a short text to share. Text size, density and light or
  /// dark stay out: they fit a person, not a theme.
  String get code => [
    _codeMark,
    hexOf(seedColor),
    palette.name,
    if (contrast != AppContrast.standard) contrast.name,
    if (black) 'black',
    if (!expressive) 'plain',
  ].join(' ');

  static const _codeMark = 'mailmux-theme';

  /// These settings with the colours of a shared [code]; null if it is none.
  /// Words this version does not know are skipped.
  ThemeSettings? withCode(String code) {
    final words = code.trim().split(RegExp(r'\s+'));
    final seed = words.length < 2 ? null : parseHex(words[1]);
    if (words.first != _codeMark || seed == null) return null;
    final rest = words.skip(2).toSet();
    T pick<T extends Enum>(List<T> values, T or) =>
        values.firstWhere((v) => rest.contains(v.name), orElse: () => or);
    return copyWith(
      seedColor: seed,
      palette: pick(AppPalette.values, AppPalette.balanced),
      contrast: pick(AppContrast.values, AppContrast.standard),
      black: rest.contains('black'),
      expressive: !rest.contains('plain'),
    );
  }

  @override
  bool operator ==(Object other) =>
      other is ThemeSettings &&
      other.seedColor == seedColor &&
      other.themeMode == themeMode &&
      other.density == density &&
      other.expressive == expressive &&
      other.palette == palette &&
      other.contrast == contrast &&
      other.black == black &&
      other.textSize == textSize;

  @override
  int get hashCode => Object.hash(
    seedColor,
    themeMode,
    density,
    expressive,
    palette,
    contrast,
    black,
    textSize,
  );
}

/// Seed colours offered in the picker.
const seedChoices = <int>[
  0xFF3F51B5, 0xFF1E88E5, 0xFF00897B, 0xFF43A047, 0xFF7CB342, 0xFFF9A825, //
  0xFFFB8C00,
  0xFFE53935,
  0xFFD81B60,
  0xFF8E24AA,
  0xFF5E35B1,
  0xFF6D4C41,
  0xFF546E7A,
];

ColorScheme buildScheme(ThemeSettings s, Brightness brightness) {
  final c = ColorScheme.fromSeed(
    seedColor: Color(s.seedColor),
    brightness: brightness,
    dynamicSchemeVariant: s.palette.variant,
    contrastLevel: s.contrast.level,
  );
  if (!s.black || brightness == Brightness.light) return c;
  Color darker(Color x) => Color.lerp(x, Colors.black, 0.4)!;
  return c.copyWith(
    surface: Colors.black,
    surfaceDim: Colors.black,
    surfaceContainerLowest: Colors.black,
    surfaceContainerLow: darker(c.surfaceContainerLow),
    surfaceContainer: darker(c.surfaceContainer),
    surfaceContainerHigh: darker(c.surfaceContainerHigh),
    surfaceContainerHighest: darker(c.surfaceContainerHighest),
  );
}

ThemeData buildTheme(ThemeSettings s, Brightness brightness) {
  final scheme = buildScheme(s, brightness);
  final variant = s.expressive
      ? StyleVariant.material3Expressive
      : StyleVariant.material3;
  final density = switch (s.density) {
    AppDensity.comfortable => VisualDensity.comfortable,
    AppDensity.standard => VisualDensity.standard,
    AppDensity.compact => VisualDensity.compact,
  };
  return ThemeData(
    colorScheme: scheme,
    fontFamily: 'Inter',
    visualDensity: density,
    typography: s.expressive ? Typography.material2025() : null,
    filledButtonTheme: FilledButtonThemeData(variant: variant),
    outlinedButtonTheme: OutlinedButtonThemeData(variant: variant),
    textButtonTheme: TextButtonThemeData(variant: variant),
    elevatedButtonTheme: ElevatedButtonThemeData(variant: variant),
    iconButtonTheme: IconButtonThemeData(variant: variant),
    floatingActionButtonTheme: FloatingActionButtonThemeData(variant: variant),
    listTileTheme: ListTileThemeData(visualDensity: density),
    pageTransitionsTheme: const PageTransitionsTheme(
      builders: {
        TargetPlatform.android: PredictiveBackPageTransitionsBuilder(),
        TargetPlatform.windows: FadeForwardsPageTransitionsBuilder(),
        TargetPlatform.linux: FadeForwardsPageTransitionsBuilder(),
        TargetPlatform.macOS: FadeForwardsPageTransitionsBuilder(),
        TargetPlatform.fuchsia: FadeForwardsPageTransitionsBuilder(),
      },
    ),
    inputDecorationTheme: const InputDecorationThemeData(
      border: OutlineInputBorder(),
    ),
  );
}
