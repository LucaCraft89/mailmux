import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../l10n/l10n.dart';
import 'auth_scaffold.dart';
import 'session_controller.dart';

class UnreachableScreen extends ConsumerWidget {
  const UnreachableScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final s = ref.watch(sessionProvider);
    return AuthScaffold(
      title: l.serverUnreachableTitle,
      subtitle: l.serverUnreachableBody(s.server?.toString() ?? ''),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          FilledButton.icon(
            onPressed: () => ref.read(sessionProvider.notifier).retry(),
            icon: const Icon(Icons.refresh),
            label: Text(l.retry),
          ),
          TextButton(
            onPressed: () => ref.read(sessionProvider.notifier).changeServer(),
            child: Text(l.changeServer),
          ),
        ],
      ),
    );
  }
}
