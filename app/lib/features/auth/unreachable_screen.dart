import 'dart:async';
import 'dart:math';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../l10n/l10n.dart';
import 'auth_scaffold.dart';
import 'session_controller.dart';

/// Goes on trying by itself, and at once when the app comes back into sight.
class UnreachableScreen extends ConsumerStatefulWidget {
  const UnreachableScreen({super.key});

  @override
  ConsumerState<UnreachableScreen> createState() => _UnreachableScreenState();
}

class _UnreachableScreenState extends ConsumerState<UnreachableScreen> {
  late final AppLifecycleListener _life;
  Timer? _next;
  int _tries = 0;

  @override
  void initState() {
    super.initState();
    _life = AppLifecycleListener(
      onHide: () => _next?.cancel(),
      onShow: () {
        _tries = 0;
        _try();
      },
    );
    _wait();
  }

  void _wait() {
    _next?.cancel();
    _next = Timer(Duration(seconds: min(10, 2 << min(_tries++, 3))), _try);
  }

  Future<void> _try() async {
    _next?.cancel();
    // What is wrong on this device does not mend by asking again and again.
    if (ref.read(sessionProvider).server == null) return;
    await ref.read(sessionProvider.notifier).retry(quietly: true);
    if (mounted) _wait();
  }

  @override
  void dispose() {
    _next?.cancel();
    _life.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final s = ref.watch(sessionProvider);
    return AuthScaffold(
      title: s.server == null
          ? l.signInUnreadableTitle
          : l.serverUnreachableTitle,
      subtitle: s.server == null
          ? l.signInUnreadable
          : l.serverUnreachableBody(s.server.toString()),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (s.problem case final p? when p.isNotEmpty)
            Padding(
              padding: const EdgeInsets.only(bottom: 16),
              child: SelectableText(
                p == 'timeout' ? l.serverNoAnswer : p,
                textAlign: TextAlign.center,
                style: Theme.of(context).textTheme.bodySmall,
              ),
            ),
          if (s.server != null)
            Padding(
              padding: const EdgeInsets.only(bottom: 16),
              child: Text(l.tryingAgain, textAlign: TextAlign.center),
            ),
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
