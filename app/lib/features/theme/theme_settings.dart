import 'package:material_ui/material_ui.dart';

enum AppDensity { comfortable, standard, compact }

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
  final DateTime? updatedAt;

  ThemeSettings copyWith({
    int? seedColor,
    ThemeMode? themeMode,
    AppDensity? density,
    bool? expressive,
  }) => ThemeSettings(
    seedColor: seedColor ?? this.seedColor,
    themeMode: themeMode ?? this.themeMode,
    density: density ?? this.density,
    expressive: expressive ?? this.expressive,
    updatedAt: DateTime.now().toUtc(),
  );

  Map<String, dynamic> toJson() => {
    'version': schemaVersion,
    'seed_color':
        '#${(seedColor & 0xFFFFFF).toRadixString(16).padLeft(6, '0')}',
    'theme_mode': themeMode.name,
    'density': density.name,
    'expressive': expressive,
    if (updatedAt != null) 'updated_at': updatedAt!.toIso8601String(),
  };

  factory ThemeSettings.fromJson(Map<String, dynamic> j) {
    int seed = defaultSeed;
    final s = j['seed_color'];
    if (s is String) {
      final v = int.tryParse(s.replaceFirst('#', ''), radix: 16);
      if (v != null) seed = 0xFF000000 | (v & 0xFFFFFF);
    }
    return ThemeSettings(
      seedColor: seed,
      themeMode: ThemeMode.values.firstWhere(
        (m) => m.name == j['theme_mode'],
        orElse: () => ThemeMode.system,
      ),
      density: AppDensity.values.firstWhere(
        (d) => d.name == j['density'],
        orElse: () => AppDensity.standard,
      ),
      expressive: j['expressive'] is bool ? j['expressive'] as bool : true,
      updatedAt: j['updated_at'] is String
          ? DateTime.tryParse(j['updated_at'] as String)
          : null,
    );
  }

  @override
  bool operator ==(Object other) =>
      other is ThemeSettings &&
      other.seedColor == seedColor &&
      other.themeMode == themeMode &&
      other.density == density &&
      other.expressive == expressive;

  @override
  int get hashCode => Object.hash(seedColor, themeMode, density, expressive);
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

ThemeData buildTheme(ThemeSettings s, Brightness brightness) {
  final scheme = ColorScheme.fromSeed(
    seedColor: Color(s.seedColor),
    brightness: brightness,
  );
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
