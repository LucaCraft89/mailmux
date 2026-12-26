import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/prefs/ui_prefs.dart';
import '../theme/theme_controller.dart';

/// Where a conversation opens on wide screens.
enum ReadingPane {
  /// List on the left, conversation on the right (the default).
  right,

  /// List across the width; a conversation replaces it.
  none,

  /// List on top, conversation underneath.
  below,
}

final readingPaneProvider =
    NotifierProvider<ReadingPaneController, ReadingPane>(
      ReadingPaneController.new,
    );

/// The layout mode, synced across the user's clients (`layout.reading_pane`).
class ReadingPaneController extends Notifier<ReadingPane> {
  static const _path = ['layout', 'reading_pane'];

  @override
  ReadingPane build() {
    final v = ref.watch(uiPrefsProvider.select((p) => p.at(_path)));
    return ReadingPane.values.firstWhere(
      (m) => m.name == v,
      orElse: () => ReadingPane.right,
    );
  }

  Future<void> set(ReadingPane mode) async {
    state = mode;
    await ref.read(uiPrefsProvider.notifier).set(_path, mode.name);
  }
}

/// Whether the window is as narrow as a phone's.
bool isPhoneWidth(BuildContext context) =>
    MediaQuery.sizeOf(context).width < 600;

/// Phones show formatted mail as wide as a computer does, to be moved
/// sideways, instead of fitting it to the screen (`layout.wide_mail`, synced).
final wideMailProvider = NotifierProvider<WideMailController, bool>(
  WideMailController.new,
);

class WideMailController extends Notifier<bool> {
  static const _path = ['layout', 'wide_mail'];

  @override
  bool build() => ref.watch(uiPrefsProvider.select((p) => p.at(_path))) == true;

  Future<void> set(bool on) async {
    state = on;
    await ref.read(uiPrefsProvider.notifier).set(_path, on ? true : null);
  }
}

/// With a dark theme, formatted mail is dark as well; false leaves it as it
/// was made (`layout.dark_mail`, synced).
final darkMailProvider = NotifierProvider<DarkMailController, bool>(
  DarkMailController.new,
);

class DarkMailController extends Notifier<bool> {
  static const _path = ['layout', 'dark_mail'];

  @override
  bool build() =>
      ref.watch(uiPrefsProvider.select((p) => p.at(_path))) != false;

  Future<void> set(bool on) async {
    state = on;
    await ref.read(uiPrefsProvider.notifier).set(_path, on ? null : false);
  }
}

/// The mail list names the files of a conversation (`layout.file_pills`,
/// synced).
final filePillsProvider = NotifierProvider<FilePillsController, bool>(
  FilePillsController.new,
);

class FilePillsController extends Notifier<bool> {
  static const _path = ['layout', 'file_pills'];

  @override
  bool build() =>
      ref.watch(uiPrefsProvider.select((p) => p.at(_path))) != false;

  Future<void> set(bool on) async {
    state = on;
    await ref.read(uiPrefsProvider.notifier).set(_path, on ? null : false);
  }
}

/// Pictures from the web wait until the user asks for them; otherwise they show
/// at once, except in likely scams and Spam (`layout.ask_images`, synced).
final askImagesProvider = NotifierProvider<AskImagesController, bool>(
  AskImagesController.new,
);

class AskImagesController extends Notifier<bool> {
  static const _path = ['layout', 'ask_images'];

  @override
  bool build() => ref.watch(uiPrefsProvider.select((p) => p.at(_path))) == true;

  Future<void> set(bool on) async {
    state = on;
    await ref.read(uiPrefsProvider.notifier).set(_path, on ? true : null);
  }
}

/// Pane sizes and the drawer's state on this device only: screens differ.
class PaneSizes {
  const PaneSizes({
    this.listWidth = defaultListWidth,
    this.listShare = defaultListShare,
    this.drawerCollapsed = false,
  });

  static const defaultListWidth = 440.0;
  static const defaultListShare = 0.42;

  /// Width of the list beside a reading pane on the right.
  final double listWidth;

  /// Share of the height the list takes above a reading pane below.
  final double listShare;

  /// The wide-screen drawer is folded down to the icon rail.
  final bool drawerCollapsed;

  PaneSizes copyWith({
    double? listWidth,
    double? listShare,
    bool? drawerCollapsed,
  }) => PaneSizes(
    listWidth: listWidth ?? this.listWidth,
    listShare: listShare ?? this.listShare,
    drawerCollapsed: drawerCollapsed ?? this.drawerCollapsed,
  );
}

final paneSizesProvider = NotifierProvider<PaneSizesController, PaneSizes>(
  PaneSizesController.new,
);

class PaneSizesController extends Notifier<PaneSizes> {
  static const _width = 'layout.list_width';
  static const _share = 'layout.list_share';
  static const _collapsed = 'layout.drawer_collapsed';

  @override
  PaneSizes build() {
    final p = ref.watch(sharedPreferencesProvider);
    return PaneSizes(
      listWidth: p.getDouble(_width) ?? PaneSizes.defaultListWidth,
      listShare: p.getDouble(_share) ?? PaneSizes.defaultListShare,
      drawerCollapsed: p.getBool(_collapsed) ?? false,
    );
  }

  /// While dragging: shown at once, saved by [save].
  void preview({double? listWidth, double? listShare}) =>
      state = state.copyWith(listWidth: listWidth, listShare: listShare);

  Future<void> save() async {
    final p = ref.read(sharedPreferencesProvider);
    await p.setDouble(_width, state.listWidth);
    await p.setDouble(_share, state.listShare);
  }

  Future<void> reset() async {
    state = state.copyWith(
      listWidth: PaneSizes.defaultListWidth,
      listShare: PaneSizes.defaultListShare,
    );
    await save();
  }

  Future<void> toggleDrawer() async {
    state = state.copyWith(drawerCollapsed: !state.drawerCollapsed);
    await ref
        .read(sharedPreferencesProvider)
        .setBool(_collapsed, state.drawerCollapsed);
  }
}
