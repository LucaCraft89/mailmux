import 'dart:convert';
import 'dart:typed_data';

import 'package:file_picker/file_picker.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/device_color/device_color.dart';
import '../../core/api/api_error.dart';
import '../../core/files/file_saver.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import 'own_files.dart';
import 'theme_controller.dart';
import 'theme_settings.dart';

/// A theme as a file: what its text code has, and the picture and font.
/// Text size, density and light or dark stay out, as in the code.
@immutable
class ThemePack {
  const ThemePack({
    required this.code,
    this.backdrop = AppBackdrop.medium,
    this.background,
    this.font,
  });

  final String code;
  final AppBackdrop backdrop;
  final Uint8List? background;
  final (String, Uint8List)? font;

  static const fileName = 'mailmux-theme.json';
  static const _version = 1;

  /// A 25 MB picture and an 8 MB font, as text.
  static const maxSize = 48 << 20;

  Uint8List encode() => utf8.encode(
    jsonEncode({
      'mailmux_theme': _version,
      'code': code,
      if (background case final b?) ...{
        'backdrop': backdrop.name,
        'background': base64Encode(b),
      },
      if (font case (final name, final data)?)
        'font': {'name': name, 'data': base64Encode(data)},
    }),
  );

  /// Null if [bytes] are no theme, or one of a version not known here.
  static ThemePack? decode(Uint8List bytes) {
    if (bytes.length > maxSize) return null;
    try {
      final j = jsonDecode(utf8.decode(bytes)) as Map<String, dynamic>;
      final code = j['code'] as String;
      if (j['mailmux_theme'] != _version ||
          const ThemeSettings().withCode(code) == null) {
        return null;
      }
      final font = j['font'] as Map<String, dynamic>?;
      final background = j['background'] as String?;
      return ThemePack(
        code: code,
        backdrop: AppBackdrop.values.firstWhere(
          (v) => v.name == j['backdrop'],
          orElse: () => AppBackdrop.medium,
        ),
        background: background == null ? null : base64Decode(background),
        font: font == null
            ? null
            : (font['name'] as String, base64Decode(font['data'] as String)),
      );
    } on FormatException {
      return null;
    } on TypeError {
      return null;
    }
  }
}

final themePackPickerProvider = Provider<Future<Uint8List?> Function()>(
  (ref) => () async {
    final files = await FilePicker.pickFiles(
      type: FileType.custom,
      allowedExtensions: const ['json'],
    );
    return files.firstOrNull?.xFile.readAsBytes();
  },
);

final themePackSaverProvider =
    Provider<Future<String?> Function(String name, Uint8List bytes)>(
      (ref) => saveBytes,
    );

/// Saves the theme in use as a file, and opens one.
class ThemePackButtons extends ConsumerStatefulWidget {
  const ThemePackButtons({super.key});

  @override
  ConsumerState<ThemePackButtons> createState() => _ThemePackButtonsState();
}

class _ThemePackButtonsState extends ConsumerState<ThemePackButtons> {
  bool _busy = false;

  Future<void> _run(Future<void> Function(ToastController toasts) job) async {
    final l = context.l10n;
    final toasts = context.toasts;
    setState(() => _busy = true);
    try {
      await job(toasts);
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _save(ToastController toasts) async {
    final l = context.l10n;
    final s = withDeviceColor(
      ref.read(themeSettingsProvider),
      ref.read(deviceColorProvider).value,
    );
    final api = ref.read(apiProvider);
    Future<Uint8List?> own(String kind, String? hash) async {
      if (hash == null) return null;
      try {
        return await api.themeFile(kind, hash);
      } on NotFoundException {
        return null; // gone from the server: not shown either
      }
    }

    final background = await own('background', s.background);
    final font = await own('font', s.font);
    final pack = ThemePack(
      code: s.code,
      backdrop: s.backdrop,
      background: background,
      font: font == null ? null : (s.fontName ?? 'font', font),
    );
    final path = await ref.read(themePackSaverProvider)(
      ThemePack.fileName,
      pack.encode(),
    );
    toasts.show(path == null ? l.downloadStarted : l.savedTo(path));
  }

  Future<void> _open(ToastController toasts) async {
    final l = context.l10n;
    final bytes = await ref.read(themePackPickerProvider)();
    if (bytes == null || !mounted) return;
    final pack = ThemePack.decode(bytes);
    if (pack == null) {
      toasts.error(l.themeCodeInvalid);
      return;
    }
    final api = ref.read(apiProvider);
    // Everything first, so that no theme is used by half.
    String? background;
    (String, String)? font;
    try {
      if (pack.background case final b?) {
        background = await api.putThemeFile('background', b);
      }
      if (pack.font case (final name, final data)?) {
        final hash = await api.putThemeFile('font', data);
        if (await loadFont(hash, data) == null) {
          toasts.error(l.themeFontInvalid);
          return;
        }
        font = (hash, name);
      }
    } on NotFoundException {
      toasts.error(l.themeFilesUnsupported);
      return;
    } on ApiException catch (e) {
      if (e.statusCode != 400) rethrow;
      toasts.error(l.themeCodeInvalid);
      return;
    }
    if (!mounted) return;
    await ref
        .read(themeSettingsProvider.notifier)
        .update(
          (t) => (t.withCode(pack.code) ?? t).copyWith(
            backdrop: pack.backdrop,
            background: () => background,
            font: () => font,
          ),
        );
    toasts.show(l.themeOpened);
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    return Wrap(
      spacing: 8,
      runSpacing: 8,
      children: [
        OutlinedButton.icon(
          key: const Key('theme.save'),
          icon: const Icon(Icons.download),
          label: Text(l.themeSave),
          onPressed: _busy ? null : () => _run(_save),
        ),
        OutlinedButton.icon(
          key: const Key('theme.open'),
          icon: const Icon(Icons.folder_open),
          label: Text(l.themeOpen),
          onPressed: _busy ? null : () => _run(_open),
        ),
      ],
    );
  }
}
