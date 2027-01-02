import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/toast/toast.dart';
import '../../core/device_color/device_color.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../../core/widgets/page_column.dart';
import 'own_files.dart';
import 'theme_controller.dart';
import 'theme_pack.dart';
import 'theme_settings.dart';

Color _on(Color c) => ThemeData.estimateBrightnessForColor(c) == Brightness.dark
    ? Colors.white
    : Colors.black;

/// The offered colours, and one of the user's own.
class SeedPicker extends ConsumerWidget {
  const SeedPicker({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final chosen = ref.watch(themeSettingsProvider.select((t) => t.seedColor));
    final device = ref.watch(deviceColorProvider).value;
    final follows =
        device != null &&
        ref.watch(themeSettingsProvider.select((t) => t.deviceColor));
    // None of the others is in use then.
    final seed = follows ? null : chosen;
    void use(int c) => ref
        .read(themeSettingsProvider.notifier)
        .update((t) => t.copyWith(seedColor: c));
    final own = seed != null && !seedChoices.contains(seed);

    Widget dot({
      Key? key,
      required String label,
      required bool selected,
      required VoidCallback onTap,
      Color? color,
      IconData? icon,
    }) => Tooltip(
      message: label,
      child: Semantics(
        button: true,
        selected: selected,
        child: InkResponse(
          key: key,
          onTap: onTap,
          radius: 24,
          child: Container(
            width: 36,
            height: 36,
            decoration: BoxDecoration(
              color: color,
              shape: BoxShape.circle,
              border: Border.all(
                width: selected ? 3 : 1,
                color: selected
                    ? cs.onSurface
                    : color == null
                    ? cs.outline
                    : Colors.transparent,
              ),
            ),
            child: icon == null
                ? null
                : Icon(
                    icon,
                    size: 18,
                    color: color == null ? cs.onSurfaceVariant : _on(color),
                  ),
          ),
        ),
      ),
    );

    return Wrap(
      spacing: 8,
      runSpacing: 8,
      children: [
        if (device != null)
          dot(
            key: const Key('theme.device'),
            label: l.themeDeviceColor,
            selected: follows,
            onTap: () => ref
                .read(themeSettingsProvider.notifier)
                .update((t) => t.copyWith(deviceColor: true)),
            color: Color(device),
            icon: follows ? Icons.check : Icons.wallpaper,
          ),
        for (final c in seedChoices)
          dot(
            label: hexOf(c),
            selected: seed == c,
            onTap: () => use(c),
            color: Color(c),
            icon: seed == c ? Icons.check : null,
          ),
        dot(
          key: const Key('theme.custom'),
          label: l.themeCustomColor,
          selected: own,
          color: own ? Color(seed) : null,
          icon: Icons.colorize,
          onTap: () async {
            final c = await showDialog<int>(
              context: context,
              builder: (_) => ColorDialog(chosen),
            );
            if (c != null) use(c);
          },
        ),
      ],
    );
  }
}

/// Picks a colour. Gives back the colour, or -1 for the usual one
/// ([canReset]).
class ColorDialog extends StatefulWidget {
  const ColorDialog(
    this.start, {
    super.key,
    this.title,
    this.swatches = const [],
    this.canReset = false,
  });
  final int start;
  final String? title;

  /// Offered above the sliders.
  final List<int> swatches;
  final bool canReset;

  @override
  State<ColorDialog> createState() => _ColorDialogState();
}

class _ColorDialogState extends State<ColorDialog> {
  late HSVColor _hsv = HSVColor.fromColor(Color(widget.start));
  late final _hex = TextEditingController(text: hexOf(widget.start));

  @override
  void dispose() {
    _hex.dispose();
    super.dispose();
  }

  void _slide(HSVColor c) => setState(() {
    _hsv = c;
    _hex.text = hexOf(c.toColor().toARGB32());
  });

  Widget _slider(
    String label,
    double value,
    HSVColor Function(double) at, {
    double max = 1,
  }) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      Text(label, style: Theme.of(context).textTheme.labelLarge),
      Stack(
        alignment: Alignment.center,
        children: [
          Container(
            height: 16,
            margin: const EdgeInsets.symmetric(horizontal: 24),
            decoration: BoxDecoration(
              borderRadius: BorderRadius.circular(8),
              gradient: LinearGradient(
                colors: [
                  for (var i = 0; i <= 6; i++) at(max * i / 6).toColor(),
                ],
              ),
            ),
          ),
          SliderTheme(
            data: const SliderThemeData(
              activeTrackColor: Colors.transparent,
              inactiveTrackColor: Colors.transparent,
            ),
            child: Slider(
              value: value,
              max: max,
              semanticFormatterCallback: (v) => '${(v / max * 100).round()}%',
              onChanged: (v) => _slide(at(v)),
            ),
          ),
        ],
      ),
    ],
  );

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final typed = parseHex(_hex.text);
    final color = _hsv.toColor();
    return AlertDialog(
      title: Text(
        widget.title ?? l.themeCustomColor,
        overflow: TextOverflow.ellipsis,
      ),
      content: SizedBox(
        width: 360,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Container(
                height: 56,
                decoration: BoxDecoration(
                  color: color,
                  borderRadius: BorderRadius.circular(16),
                ),
              ),
              const SizedBox(height: 16),
              if (widget.swatches.isNotEmpty)
                Padding(
                  padding: const EdgeInsets.only(bottom: 16),
                  child: Wrap(
                    children: [
                      for (final v in widget.swatches)
                        IconButton(
                          tooltip: hexOf(v),
                          isSelected: color.toARGB32() == v,
                          icon: Icon(Icons.circle, size: 32, color: Color(v)),
                          selectedIcon: Icon(
                            Icons.check_circle,
                            size: 32,
                            color: Color(v),
                          ),
                          onPressed: () => _slide(HSVColor.fromColor(Color(v))),
                        ),
                    ],
                  ),
                ),
              _slider(l.colorHue, _hsv.hue, _hsv.withHue, max: 360),
              _slider(l.colorSaturation, _hsv.saturation, _hsv.withSaturation),
              _slider(l.colorBrightness, _hsv.value, _hsv.withValue),
              const SizedBox(height: 8),
              TextField(
                key: const Key('theme.hex'),
                controller: _hex,
                autocorrect: false,
                decoration: InputDecoration(
                  labelText: l.colorHex,
                  errorText: typed == null ? l.colorHexInvalid : null,
                ),
                onChanged: (v) {
                  final c = parseHex(v);
                  setState(() {
                    if (c != null) _hsv = HSVColor.fromColor(Color(c));
                  });
                },
              ),
            ],
          ),
        ),
      ),
      actions: [
        if (widget.canReset)
          TextButton(
            key: const Key('color.reset'),
            onPressed: () => Navigator.of(context).pop(-1),
            child: Text(l.resetSection),
          ),
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('theme.useColor'),
          onPressed: typed == null
              ? null
              : () => Navigator.of(context).pop(typed),
          child: Text(l.colorUse),
        ),
      ],
    );
  }
}

/// Everything about the look.
class ThemeScreen extends ConsumerWidget {
  const ThemeScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final t = Theme.of(context);
    final s = withDeviceColor(
      ref.watch(themeSettingsProvider),
      ref.watch(deviceColorProvider).value,
    );
    void change(ThemeSettings Function(ThemeSettings) f) =>
        ref.read(themeSettingsProvider.notifier).update(f);

    Widget title(String text) => Padding(
      padding: const EdgeInsets.only(top: 24, bottom: 8),
      child: Text(text, style: t.textTheme.titleSmall),
    );

    final hint = t.textTheme.bodySmall?.copyWith(
      color: t.colorScheme.onSurfaceVariant,
    );

    return Scaffold(
      appBar: AppBar(
        title: Text(l.themeTitle),
        actions: [
          IconButton(
            key: const Key('theme.reset'),
            tooltip: l.themeReset,
            icon: const Icon(Icons.restart_alt),
            onPressed: () {
              const d = ThemeSettings();
              change(
                (t) => t
                    .withCode(d.code)!
                    .copyWith(
                      textSize: d.textSize,
                      background: () => null,
                      appFont: d.appFont,
                      font: () => null,
                    ),
              );
            },
          ),
        ],
      ),
      body: PageColumn(
        maxWidth: 640,
        child: ListView(
          padding: const EdgeInsets.fromLTRB(16, 0, 16, 32),
          children: [
            title(l.seedColor),
            const SeedPicker(),
            title(l.themePalette),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                for (final p in AppPalette.values)
                  ChoiceChip(
                    key: Key('theme.palette.${p.name}'),
                    avatar: _Swatch(
                      buildScheme(s.copyWith(palette: p), t.brightness),
                    ),
                    showCheckmark: false,
                    label: Text(switch (p) {
                      AppPalette.balanced => l.paletteBalanced,
                      AppPalette.vivid => l.paletteVivid,
                      AppPalette.exact => l.paletteExact,
                      AppPalette.playful => l.palettePlayful,
                      AppPalette.soft => l.paletteSoft,
                      AppPalette.grey => l.paletteGrey,
                    }),
                    selected: s.palette == p,
                    onSelected: (_) => change((t) => t.copyWith(palette: p)),
                  ),
              ],
            ),
            title(l.themeContrast),
            SegmentedButton<AppContrast>(
              key: const Key('theme.contrast'),
              showSelectedIcon: false,
              segments: [
                for (final (v, text) in [
                  (AppContrast.standard, l.contrastStandard),
                  (AppContrast.medium, l.contrastMedium),
                  (AppContrast.high, l.contrastHigh),
                ])
                  ButtonSegment(value: v, label: Text(text, maxLines: 1)),
              ],
              selected: {s.contrast},
              onSelectionChanged: (v) =>
                  change((t) => t.copyWith(contrast: v.first)),
            ),
            const SizedBox(height: 8),
            SwitchListTile(
              key: const Key('theme.black'),
              contentPadding: EdgeInsets.zero,
              title: Text(l.themeBlack),
              subtitle: Text(l.themeBlackHint),
              value: s.black,
              onChanged: (v) => change((t) => t.copyWith(black: v)),
            ),
            title(l.themeCorners),
            SegmentedButton<AppCorners>(
              key: const Key('theme.corners'),
              showSelectedIcon: false,
              segments: [
                for (final (v, text) in [
                  (AppCorners.square, l.cornersSquare),
                  (AppCorners.standard, l.contrastStandard),
                  (AppCorners.round, l.cornersRound),
                ])
                  ButtonSegment(value: v, label: Text(text, maxLines: 1)),
              ],
              selected: {s.corners},
              onSelectionChanged: (v) =>
                  change((t) => t.copyWith(corners: v.first)),
            ),
            title(l.themeBackground),
            const _OwnFile(font: false),
            if (s.background != null) ...[
              const SizedBox(height: 8),
              SegmentedButton<AppBackdrop>(
                key: const Key('theme.backdrop'),
                showSelectedIcon: false,
                segments: [
                  for (final (v, text) in [
                    (AppBackdrop.subtle, l.backdropSubtle),
                    (AppBackdrop.medium, l.contrastMedium),
                    (AppBackdrop.strong, l.backdropStrong),
                  ])
                    ButtonSegment(value: v, label: Text(text, maxLines: 1)),
                ],
                selected: {s.backdrop},
                onSelectionChanged: (v) =>
                    change((t) => t.copyWith(backdrop: v.first)),
              ),
            ],
            const SizedBox(height: 4),
            Text(l.themeBackgroundHint, style: hint),
            title(l.themeFont),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                for (final (v, name) in const [
                  (AppFont.inter, 'Inter'),
                  (AppFont.googleSans, 'Google Sans Flex'),
                ])
                  ChoiceChip(
                    key: Key('theme.font.${v.name}'),
                    label: Text(name),
                    selected: s.font == null && s.appFont == v,
                    // The user's own would hide the choice.
                    onSelected: (_) =>
                        change((t) => t.copyWith(appFont: v, font: () => null)),
                  ),
              ],
            ),
            const SizedBox(height: 4),
            Text(l.themeFontGoogleHint, style: hint),
            const SizedBox(height: 8),
            const _OwnFile(font: true),
            const SizedBox(height: 4),
            Text(l.themeFontHint, style: hint),
            title(l.textSize),
            SegmentedButton<AppTextSize>(
              key: const Key('theme.textSize'),
              showSelectedIcon: false,
              segments: [
                for (final v in AppTextSize.values)
                  ButtonSegment(
                    value: v,
                    tooltip: '${(v.factor * 100).round()}%',
                    // Each in its own size, whatever the current one.
                    label: Text(
                      'A',
                      textScaler: TextScaler.linear(v.factor * 1.2),
                      semanticsLabel: '${(v.factor * 100).round()}%',
                    ),
                  ),
              ],
              selected: {s.textSize},
              onSelectionChanged: (v) =>
                  change((t) => t.copyWith(textSize: v.first)),
            ),
            const SizedBox(height: 4),
            Text(l.textSizeHint, style: hint),
            title(l.themeShare),
            Text(l.themeShareHint, style: hint),
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                OutlinedButton.icon(
                  key: const Key('theme.copy'),
                  icon: const Icon(Icons.copy),
                  label: Text(l.themeCopy),
                  onPressed: () async {
                    final toasts = context.toasts;
                    await Clipboard.setData(ClipboardData(text: s.code));
                    toasts.show(l.themeCopied);
                  },
                ),
                OutlinedButton.icon(
                  key: const Key('theme.paste'),
                  icon: const Icon(Icons.input),
                  label: Text(l.themePaste),
                  onPressed: () async {
                    final code = await showDialog<String>(
                      context: context,
                      builder: (_) => const _CodeDialog(),
                    );
                    if (code != null) change((t) => t.withCode(code) ?? t);
                  },
                ),
              ],
            ),
            const SizedBox(height: 16),
            Text(l.themeFileHint, style: hint),
            const SizedBox(height: 8),
            const ThemePackButtons(),
          ],
        ),
      ),
    );
  }
}

/// Chooses or removes the user's own picture or font.
class _OwnFile extends ConsumerStatefulWidget {
  const _OwnFile({required this.font});
  final bool font;

  @override
  ConsumerState<_OwnFile> createState() => _OwnFileState();
}

class _OwnFileState extends ConsumerState<_OwnFile> {
  bool _busy = false;

  String get _kind => widget.font ? 'font' : 'background';

  Future<void> _choose() async {
    final l = context.l10n;
    final toasts = context.toasts;
    final picked = await ref.read(themeFilePickerProvider)(font: widget.font);
    if (picked == null || !mounted) return;
    final (name, bytes) = picked;
    setState(() => _busy = true);
    try {
      final hash = await ref.read(apiProvider).putThemeFile(_kind, bytes);
      if (widget.font && await loadFont(hash, bytes) == null) {
        await ref.read(apiProvider).deleteThemeFile(_kind, hash);
        toasts.error(l.themeFontInvalid);
        return;
      }
      if (!mounted) return;
      await ref
          .read(themeSettingsProvider.notifier)
          .update(
            (t) => widget.font
                ? t.copyWith(font: () => (hash, name))
                : t.copyWith(background: () => hash),
          );
    } on NotFoundException {
      toasts.error(l.themeFilesUnsupported);
    } on ApiException catch (e) {
      toasts.error(
        e.statusCode == 400
            ? (widget.font ? l.themeFontInvalid : l.themeBackgroundInvalid)
            : describeError(l, e),
      );
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _remove(String hash) async {
    await ref
        .read(themeSettingsProvider.notifier)
        .update(
          (t) => widget.font
              ? t.copyWith(font: () => null)
              : t.copyWith(background: () => null),
        );
    try {
      await ref.read(apiProvider).deleteThemeFile(_kind, hash);
    } on ApiException {
      // Out of use already; the server drops old files by itself.
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final s = ref.watch(themeSettingsProvider);
    final hash = widget.font ? s.font : s.background;
    return Wrap(
      spacing: 8,
      runSpacing: 8,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        OutlinedButton.icon(
          key: Key('theme.$_kind.choose'),
          icon: _busy
              ? const SizedBox.square(
                  dimension: 18,
                  child: CircularProgressIndicator(strokeWidth: 2),
                )
              : Icon(widget.font ? Icons.font_download : Icons.image_outlined),
          label: Text(
            widget.font
                ? s.fontName ?? l.themeFontChoose
                : l.themeBackgroundChoose,
          ),
          onPressed: _busy ? null : _choose,
        ),
        if (hash != null)
          TextButton(
            key: Key('theme.$_kind.remove'),
            onPressed: _busy ? null : () => _remove(hash),
            child: Text(l.remove),
          ),
      ],
    );
  }
}

/// The three main colours of a palette.
class _Swatch extends StatelessWidget {
  const _Swatch(this.scheme);
  final ColorScheme scheme;

  @override
  Widget build(BuildContext context) => ClipOval(
    child: Row(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        for (final c in [
          scheme.primary,
          scheme.secondaryContainer,
          scheme.tertiary,
        ])
          Expanded(child: ColoredBox(color: c)),
      ],
    ),
  );
}

class _CodeDialog extends StatefulWidget {
  const _CodeDialog();

  @override
  State<_CodeDialog> createState() => _CodeDialogState();
}

class _CodeDialogState extends State<_CodeDialog> {
  final _code = TextEditingController();

  @override
  void dispose() {
    _code.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final ok = const ThemeSettings().withCode(_code.text) != null;
    return AlertDialog(
      scrollable: true,
      title: Text(l.themePaste),
      content: SizedBox(
        width: 360,
        child: TextField(
          key: const Key('theme.code'),
          controller: _code,
          autofocus: true,
          autocorrect: false,
          decoration: InputDecoration(
            labelText: l.themeCode,
            errorText: ok || _code.text.isEmpty ? null : l.themeCodeInvalid,
          ),
          onChanged: (_) => setState(() {}),
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('theme.useCode'),
          onPressed: ok ? () => Navigator.of(context).pop(_code.text) : null,
          child: Text(l.themeUse),
        ),
      ],
    );
  }
}
