import 'dart:ui' as ui;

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

/// How round everything is.
enum AppCorners {
  square(0.25),
  standard(1),
  round(1.6);

  const AppCorners(this.factor);
  final double factor;
}

/// The font of the app.
enum AppFont {
  /// Inter, and the device's fonts for code and mail.
  inter,

  /// Google Sans Flex, and Google Sans Code for code, in mail too.
  googleSans,
}

/// How much of the user's own picture shows behind the mail. Where text
/// needs it, less does.
enum AppBackdrop {
  subtle(0.92),
  medium(0.82),
  strong(0.68);

  const AppBackdrop(this.cover);
  final double cover;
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
    this.deviceColor = false,
    this.themeMode = ThemeMode.system,
    this.density = AppDensity.standard,
    this.expressive = true,
    this.palette = AppPalette.balanced,
    this.contrast = AppContrast.standard,
    this.black = false,
    this.textSize = AppTextSize.standard,
    this.corners = AppCorners.standard,
    this.background,
    this.backdrop = AppBackdrop.medium,
    this.appFont = AppFont.inter,
    this.font,
    this.fontName,
    this.updatedAt,
  });

  static const int defaultSeed = 0xFF228B22;
  static const int schemaVersion = 1;

  /// ARGB seed for `ColorScheme.fromSeed`.
  final int seedColor;

  /// Take the colour of the device instead, where it has one.
  final bool deviceColor;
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
  final AppCorners corners;

  /// The user's own picture on the server, by its hash.
  final String? background;
  final AppBackdrop backdrop;
  final AppFont appFont;

  /// The user's own font on the server, by its hash, and the file's name. It
  /// takes the place of [appFont], except for code and mail.
  final String? font;
  final String? fontName;
  final DateTime? updatedAt;

  ThemeSettings copyWith({
    int? seedColor,
    bool? deviceColor,
    ThemeMode? themeMode,
    AppDensity? density,
    bool? expressive,
    AppPalette? palette,
    AppContrast? contrast,
    bool? black,
    AppTextSize? textSize,
    AppCorners? corners,
    AppBackdrop? backdrop,
    AppFont? appFont,
    String? Function()? background,
    (String, String)? Function()? font,
  }) => ThemeSettings(
    seedColor: seedColor ?? this.seedColor,
    // Choosing a colour ends following the device.
    deviceColor: deviceColor ?? (seedColor == null && this.deviceColor),
    themeMode: themeMode ?? this.themeMode,
    density: density ?? this.density,
    expressive: expressive ?? this.expressive,
    palette: palette ?? this.palette,
    contrast: contrast ?? this.contrast,
    black: black ?? this.black,
    textSize: textSize ?? this.textSize,
    corners: corners ?? this.corners,
    backdrop: backdrop ?? this.backdrop,
    background: background == null ? this.background : background(),
    appFont: appFont ?? this.appFont,
    font: font == null ? this.font : font()?.$1,
    fontName: font == null ? fontName : font()?.$2,
    updatedAt: DateTime.now().toUtc(),
  );

  Map<String, dynamic> toJson() => {
    'version': schemaVersion,
    'seed_color': hexOf(seedColor),
    'device_color': deviceColor,
    'theme_mode': themeMode.name,
    'density': density.name,
    'expressive': expressive,
    'palette': palette.name,
    'contrast': contrast.name,
    'black': black,
    'text_size': textSize.name,
    'corners': corners.name,
    'backdrop': backdrop.name,
    // Null, not left out: the preferences are merged.
    'background': background,
    'app_font': appFont.name,
    'font': font,
    'font_name': fontName,
    if (updatedAt != null) 'updated_at': updatedAt!.toIso8601String(),
  };

  factory ThemeSettings.fromJson(Map<String, dynamic> j) {
    final s = j['seed_color'];
    String? text(String k) => j[k] is String ? j[k] as String : null;
    return ThemeSettings(
      seedColor: (s is String ? parseHex(s) : null) ?? defaultSeed,
      deviceColor: j['device_color'] == true,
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
      corners: _named(AppCorners.values, j['corners'], AppCorners.standard),
      backdrop: _named(AppBackdrop.values, j['backdrop'], AppBackdrop.medium),
      background: text('background'),
      appFont: _named(AppFont.values, j['app_font'], AppFont.inter),
      font: text('font'),
      fontName: text('font_name'),
      updatedAt: j['updated_at'] is String
          ? DateTime.tryParse(j['updated_at'] as String)
          : null,
    );
  }

  /// The colours and corners as a short text to share. Text size, density and light or
  /// dark stay out: they fit a person, not a theme.
  String get code => [
    _codeMark,
    hexOf(seedColor),
    palette.name,
    if (contrast != AppContrast.standard) contrast.name,
    if (black) 'black',
    if (!expressive) 'plain',
    if (corners != AppCorners.standard) corners.name,
    if (appFont != AppFont.inter) appFont.name,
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
      corners: pick(AppCorners.values, AppCorners.standard),
      appFont: pick(AppFont.values, AppFont.inter),
    );
  }

  @override
  bool operator ==(Object other) =>
      other is ThemeSettings &&
      other.seedColor == seedColor &&
      other.deviceColor == deviceColor &&
      other.themeMode == themeMode &&
      other.density == density &&
      other.expressive == expressive &&
      other.palette == palette &&
      other.contrast == contrast &&
      other.black == black &&
      other.textSize == textSize &&
      other.corners == corners &&
      other.background == background &&
      other.backdrop == backdrop &&
      other.appFont == appFont &&
      other.font == font &&
      other.fontName == fontName;

  @override
  int get hashCode => Object.hash(
    seedColor,
    deviceColor,
    themeMode,
    density,
    expressive,
    palette,
    contrast,
    black,
    textSize,
    corners,
    background,
    backdrop,
    appFont,
    font,
    fontName,
  );
}

/// Corners of the app's own shapes, as round as the user wants them.
@immutable
class Corners extends ThemeExtension<Corners> {
  const Corners(this.factor);
  final double factor;

  /// [radius] is what the standard look has.
  static BorderRadius of(BuildContext context, double radius) =>
      BorderRadius.circular(
        radius * (Theme.of(context).extension<Corners>()?.factor ?? 1),
      );

  @override
  Corners copyWith() => this;

  @override
  Corners lerp(Corners? other, double t) =>
      Corners(ui.lerpDouble(factor, other?.factor ?? factor, t)!);
}

/// The font for codes, commands and the like.
@immutable
class CodeFont extends ThemeExtension<CodeFont> {
  const CodeFont(this.family);

  /// Null for the device's own.
  final String? family;

  static TextStyle of(
    BuildContext context, {
    double? size,
    double? height,
  }) => TextStyle(
    fontFamily: Theme.of(context).extension<CodeFont>()?.family ?? 'monospace',
    fontFamilyFallback: const ['monospace', 'Consolas', 'Menlo', 'Courier New'],
    fontSize: size,
    height: height,
  );

  @override
  CodeFont copyWith() => this;

  @override
  CodeFont lerp(CodeFont? other, double t) => t < 0.5 ? this : other ?? this;
}

/// Seed colours offered in the picker.
const seedChoices = <int>[
  0xFF228B22,
  0xFF3F51B5,
  0xFF1E88E5,
  0xFF00897B,
  0xFF43A047,
  0xFF7CB342,
  0xFFF9A825, //
  0xFFFB8C00,
  0xFFE53935,
  0xFFD81B60,
  0xFF8E24AA,
  0xFF5E35B1,
  0xFF6D4C41,
  0xFF546E7A,
];

/// [device] is the device's own colour.
ThemeSettings withDeviceColor(ThemeSettings s, int? device) =>
    s.deviceColor && device != null ? s.copyWith(seedColor: device) : s;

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

/// [font] is the family of the user's own or chosen font, once loaded, and
/// [codeFont] the one for code.
ThemeData buildTheme(
  ThemeSettings s,
  Brightness brightness, {
  String? font,
  String? codeFont,
}) {
  final scheme = buildScheme(s, brightness);
  final variant = s.expressive
      ? StyleVariant.material3Expressive
      : StyleVariant.material3;
  final density = switch (s.density) {
    AppDensity.comfortable => VisualDensity.comfortable,
    AppDensity.standard => VisualDensity.standard,
    AppDensity.compact => VisualDensity.compact,
  };
  final f = s.corners.factor;
  RoundedRectangleBorder? shape(double radius) => f == 1
      ? null
      : RoundedRectangleBorder(borderRadius: BorderRadius.circular(radius * f));
  // Buttons and other pills are as round as can be already.
  final pill = f < 1 ? shape(32) : null;
  final button = pill == null
      ? null
      : ButtonStyle(shape: WidgetStatePropertyAll(pill));
  return ThemeData(
    colorScheme: scheme,
    fontFamily: font ?? 'Inter',
    fontFamilyFallback: font == null ? null : const ['Inter'],
    extensions: [Corners(f), CodeFont(codeFont)],
    cardTheme: CardThemeData(shape: shape(12)),
    dialogTheme: DialogThemeData(shape: shape(28)),
    chipTheme: ChipThemeData(shape: shape(8)),
    popupMenuTheme: PopupMenuThemeData(shape: shape(f > 1 ? 12 : 4)),
    searchBarTheme: SearchBarThemeData(
      shape: pill == null ? null : WidgetStatePropertyAll(pill),
    ),
    navigationDrawerTheme: NavigationDrawerThemeData(indicatorShape: pill),
    navigationRailTheme: NavigationRailThemeData(indicatorShape: pill),
    segmentedButtonTheme: SegmentedButtonThemeData(style: button),
    bottomSheetTheme: BottomSheetThemeData(
      shape: f == 1
          ? null
          : RoundedRectangleBorder(
              borderRadius: BorderRadius.vertical(top: Radius.circular(28 * f)),
            ),
    ),
    visualDensity: density,
    typography: s.expressive ? Typography.material2025() : null,
    filledButtonTheme: FilledButtonThemeData(variant: variant, style: button),
    outlinedButtonTheme: OutlinedButtonThemeData(
      variant: variant,
      style: button,
    ),
    textButtonTheme: TextButtonThemeData(variant: variant, style: button),
    elevatedButtonTheme: ElevatedButtonThemeData(
      variant: variant,
      style: button,
    ),
    iconButtonTheme: IconButtonThemeData(variant: variant, style: button),
    floatingActionButtonTheme: FloatingActionButtonThemeData(
      variant: variant,
      shape: shape(16),
    ),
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
    inputDecorationTheme: InputDecorationThemeData(
      border: OutlineInputBorder(
        borderRadius: BorderRadius.circular(f > 1 ? 16 : 4 * f),
      ),
    ),
  );
}
