import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/core/providers.dart';
import 'package:mailmux/core/storage/credential_store.dart';
import 'package:mailmux/features/mail/html_document.dart';
import 'package:mailmux/features/theme/app_fonts.dart';
import 'package:mailmux/features/theme/theme_controller.dart';
import 'package:mailmux/features/theme/theme_screen.dart';
import 'package:mailmux/features/theme/theme_settings.dart';
import 'package:mailmux/l10n/l10n.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

double _contrast(Color a, Color b) {
  final (x, y) = (a.computeLuminance(), b.computeLuminance());
  return ((x > y ? x : y) + 0.05) / ((x > y ? y : x) + 0.05);
}

void main() {
  test('settings survive storage and old documents', () {
    const t = ThemeSettings(
      seedColor: 0xFF102030,
      palette: AppPalette.vivid,
      contrast: AppContrast.high,
      black: true,
      textSize: AppTextSize.large,
      corners: AppCorners.round,
      background: 'h1',
      backdrop: AppBackdrop.strong,
      appFont: AppFont.googleSans,
      font: 'h2',
      fontName: 'My.ttf',
    );
    expect(ThemeSettings.fromJson(t.toJson()), t);
    // Taken out again, and said so to the merged preferences.
    final without = t.copyWith(background: () => null, font: () => null);
    expect(without.toJson(), containsPair('background', null));
    expect(without.toJson(), containsPair('font_name', null));
    expect(ThemeSettings.fromJson(without.toJson()), without);
    expect(ThemeSettings.fromJson(const {}), const ThemeSettings());
    expect(
      ThemeSettings.fromJson(const {'seed_color': 'x', 'palette': 7}),
      const ThemeSettings(),
    );
  });

  testWidgets('Google Sans is read once chosen, for code and mail too', (
    tester,
  ) async {
    SharedPreferences.setMockInitialValues({});
    final prefs = await SharedPreferences.getInstance();
    final c = ProviderContainer(
      overrides: [
        sharedPreferencesProvider.overrideWithValue(prefs),
        credentialStoreProvider.overrideWithValue(MemoryCredentialStore()),
      ],
    );
    addTearDown(c.dispose);
    c.listen(googleSansProvider, (_, _) {});
    await tester.runAsync(() => c.read(googleSansProvider.future));
    expect(c.read(googleSansProvider).value, isNull);
    await c
        .read(themeSettingsProvider.notifier)
        .update((t) => t.copyWith(appFont: AppFont.googleSans));
    final fonts = (await tester.runAsync(
      () => c.read(googleSansProvider.future),
    ))!;
    final d = buildSandboxedDocument('<p>a</p>', fonts: fonts.mailStyle('<p>'));
    expect(d, contains("html,body{font-family:'Mailmux Sans'"));
    expect(d, isNot(contains('Mailmux Code')));
    expect(fonts.mailStyle('<PRE>x'), contains('monospace}'));
    // Fonts in a style would end the style tag with a stray '<'.
    expect(fonts.mailStyle('<pre>'), isNot(contains('<')));
    final t = buildTheme(
      const ThemeSettings(),
      Brightness.dark,
      font: GoogleSans.family,
      codeFont: GoogleSans.codeFamily,
    );
    expect(t.textTheme.bodyMedium!.fontFamily, GoogleSans.family);
    expect(t.textTheme.bodyMedium!.fontFamilyFallback, ['Inter']);
    expect(t.extension<CodeFont>()!.family, GoogleSans.codeFamily);
  });

  test('a shared theme brings its font', () {
    const t = ThemeSettings(appFont: AppFont.googleSans);
    expect(t.code, endsWith(' googleSans'));
    expect(const ThemeSettings().withCode(t.code)!.appFont, AppFont.googleSans);
    expect(t.withCode(const ThemeSettings().code)!.appFont, AppFont.inter);
  });

  test('follows the colour of the device until one is chosen', () {
    const t = ThemeSettings(seedColor: 0xFF102030, deviceColor: true);
    expect(ThemeSettings.fromJson(t.toJson()), t);
    expect(withDeviceColor(t, 0xFFABCDEF).seedColor, 0xFFABCDEF);
    expect(withDeviceColor(t, null).seedColor, 0xFF102030);
    expect(
      withDeviceColor(const ThemeSettings(), 0xFFABCDEF).seedColor,
      ThemeSettings.defaultSeed,
    );
    expect(t.copyWith(black: true).deviceColor, isTrue);
    expect(t.copyWith(seedColor: 0xFF102030).deviceColor, isFalse);
  });

  test('a shared theme changes the colours only', () {
    const theirs = ThemeSettings(
      seedColor: 0xFF102030,
      palette: AppPalette.soft,
      contrast: AppContrast.medium,
      black: true,
      expressive: false,
      corners: AppCorners.square,
      background: 'mine',
      textSize: AppTextSize.largest,
    );
    expect(theirs.code, 'mailmux-theme #102030 soft medium black plain square');
    const mine = ThemeSettings(
      themeMode: ThemeMode.dark,
      density: AppDensity.compact,
    );
    final got = mine.withCode(' ${theirs.code} newer ')!;
    expect(got.code, theirs.code);
    expect(got.corners, AppCorners.square);
    expect(got.background, isNull);
    expect(got.textSize, AppTextSize.standard);
    expect(got.themeMode, ThemeMode.dark);
    expect(got.density, AppDensity.compact);
    for (final bad in ['', 'mailmux-theme', 'mailmux-theme red', '#102030']) {
      expect(mine.withCode(bad), isNull, reason: bad);
    }
  });

  test('text stays readable whatever the colour', () {
    for (final seed in [0xFF000000, 0xFFFFFFFF, 0xFFFFFF00, 0xFF3F51B5]) {
      for (final p in AppPalette.values) {
        for (final black in [false, true]) {
          for (final b in Brightness.values) {
            final c = buildScheme(
              ThemeSettings(seedColor: seed, palette: p, black: black),
              b,
            );
            for (final (fg, bg) in [
              (c.onSurface, c.surface),
              (c.onSurface, c.surfaceContainerHighest),
              (c.onSurfaceVariant, c.surfaceContainerHigh),
              (c.onPrimary, c.primary),
              (c.onPrimaryContainer, c.primaryContainer),
              (c.onSecondaryContainer, c.secondaryContainer),
              (c.primary, c.surface),
            ]) {
              expect(
                _contrast(fg, bg),
                greaterThan(4.4),
                reason: '${hexOf(seed)} $p $b black: $black $fg on $bg',
              );
            }
          }
        }
      }
    }
  });

  testWidgets('the theme screen changes, shares and resets', (tester) async {
    tester.view
      ..physicalSize = const Size(360, 1400)
      ..devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    String? clip;
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (c) async {
        if (c.method == 'Clipboard.setData') {
          clip = (c.arguments as Map)['text'] as String;
        }
        return null;
      },
    );
    tester.view.physicalSize = const Size(800, 1600);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    const device = MethodChannel('mailmux/device_color');
    final messenger = tester.binding.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(device, (_) async => 0x445566);
    addTearDown(() => messenger.setMockMethodCallHandler(device, null));
    SharedPreferences.setMockInitialValues({'appearance_sync': false});
    final sp = await SharedPreferences.getInstance();
    final c = ProviderContainer(
      overrides: [sharedPreferencesProvider.overrideWithValue(sp)],
    );
    addTearDown(c.dispose);
    await tester.pumpWidget(
      UncontrolledProviderScope(
        container: c,
        child: const MaterialApp(
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          home: ThemeScreen(),
        ),
      ),
    );
    ThemeSettings now() => c.read(themeSettingsProvider);
    Future<void> tap(String key) async {
      await tester.tap(find.byKey(Key(key)));
      await tester.pumpAndSettle();
    }

    await tester.pumpAndSettle();
    await tap('theme.device');
    expect(now().deviceColor, isTrue);
    expect(find.byIcon(Icons.check), findsOneWidget);

    await tap('theme.palette.vivid');
    await tap('theme.black');
    await tester.tap(find.text('High'));
    await tester.pumpAndSettle();
    expect(now().palette, AppPalette.vivid);
    expect(now().black, isTrue);
    expect(now().contrast, AppContrast.high);

    await tap('theme.custom');
    await tester.enterText(find.byKey(const Key('theme.hex')), 'zz');
    await tester.pump();
    await tap('theme.useColor');
    expect(find.byKey(const Key('theme.hex')), findsOneWidget);
    await tester.enterText(find.byKey(const Key('theme.hex')), '123456');
    await tester.pump();
    await tap('theme.useColor');
    expect(now().seedColor, 0xFF123456);
    expect(now().deviceColor, isFalse);

    await tester.tap(find.byKey(const Key('theme.copy')));
    await tester.pump();
    expect(clip, 'mailmux-theme #123456 vivid high black');

    await tap('theme.paste');
    await tester.enterText(
      find.byKey(const Key('theme.code')),
      'mailmux-theme #abcdef soft',
    );
    await tester.pump();
    await tap('theme.useCode');
    expect(now().seedColor, 0xFFABCDEF);
    expect(now().black, isFalse);

    await tap('theme.reset');
    expect(now(), const ThemeSettings());
  });
}
