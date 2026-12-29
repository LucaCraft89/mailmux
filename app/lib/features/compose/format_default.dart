import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../l10n/l10n.dart';
import '../../core/prefs/ui_prefs.dart';
import 'body_editor.dart' show formatName;
import 'outgoing.dart';

final defaultBodyFormatProvider =
    NotifierProvider<DefaultBodyFormatController, BodyFormat>(
      DefaultBodyFormatController.new,
    );

/// The format new messages and replies start in. Changing the format inside
/// one composer leaves it alone. Synced (`sending.format`).
class DefaultBodyFormatController extends Notifier<BodyFormat> {
  static const _path = ['sending', 'format'];

  static BodyFormat of(UiPrefs p) {
    final v = p.at(_path);
    return BodyFormat.values.firstWhere(
      (f) => f.name == v,
      orElse: () => BodyFormat.markdown,
    );
  }

  @override
  BodyFormat build() => ref.watch(uiPrefsProvider.select(of));

  Future<void> set(BodyFormat f) async {
    state = f;
    await ref.read(uiPrefsProvider.notifier).set(_path, f.name);
  }
}

class DefaultFormatPanel extends ConsumerWidget {
  const DefaultFormatPanel({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final format = ref.watch(defaultBodyFormatProvider);
    return ListTile(
      leading: const Icon(Icons.text_format),
      title: Text(l.defaultFormat),
      subtitle: Text(l.defaultFormatHint),
      trailing: DropdownButton<BodyFormat>(
        key: const Key('settings.defaultFormat'),
        value: format,
        underline: const SizedBox.shrink(),
        onChanged: (v) {
          if (v != null) ref.read(defaultBodyFormatProvider.notifier).set(v);
        },
        items: [
          for (final f in BodyFormat.values)
            DropdownMenuItem(
              key: Key('settings.defaultFormat.${f.name}'),
              value: f,
              child: Text(formatName(l, f)),
            ),
        ],
      ),
    );
  }
}
