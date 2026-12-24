import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import 'theme_controller.dart';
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
    final seed = ref.watch(themeSettingsProvider.select((t) => t.seedColor));
    void use(int c) => ref
        .read(themeSettingsProvider.notifier)
        .update((t) => t.copyWith(seedColor: c));
    final own = !seedChoices.contains(seed);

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
              builder: (_) => _ColorDialog(seed),
            );
            if (c != null) use(c);
          },
        ),
      ],
    );
  }
}

class _ColorDialog extends StatefulWidget {
  const _ColorDialog(this.start);
  final int start;

  @override
  State<_ColorDialog> createState() => _ColorDialogState();
}

class _ColorDialogState extends State<_ColorDialog> {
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
      title: Text(l.themeCustomColor),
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

/// Everything about the colours and the text size.
class ThemeScreen extends ConsumerWidget {
  const ThemeScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final t = Theme.of(context);
    final s = ref.watch(themeSettingsProvider);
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
              change((t) => t.withCode(d.code)!.copyWith(textSize: d.textSize));
            },
          ),
        ],
      ),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 640),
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
            ],
          ),
        ),
      ),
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
