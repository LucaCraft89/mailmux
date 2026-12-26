import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../../l10n/l10n.dart';
import '../activity.dart';

/// Fills a page or a pane that is loading. What takes more than a moment
/// says what it is, and later what exactly it waits for and how long already.
class Loading extends StatefulWidget {
  const Loading({super.key});

  @override
  State<Loading> createState() => _LoadingState();
}

class _LoadingState extends State<Loading> {
  /// In seconds: before that, words would only flicker.
  static const _say = 1, _explain = 4;

  late final Timer _tick;
  int _seconds = 0;

  @override
  void initState() {
    super.initState();
    _tick = Timer.periodic(
      const Duration(seconds: 1),
      (_) => setState(() => _seconds++),
    );
  }

  @override
  void dispose() {
    _tick.cancel();
    super.dispose();
  }

  String _what(AppLocalizations l, Doing d) => switch (d.step) {
    DoingStep.signIn => l.loadingSignIn,
    DoingStep.savedMail => l.loadingSavedMail,
    DoingStep.connect => l.loadingConnect(d.host ?? ''),
    DoingStep.user => l.loadingUser,
    DoingStep.mailList => l.loadingMailList,
    DoingStep.mail => l.loadingMail,
    DoingStep.accounts => l.loadingAccounts,
    DoingStep.settings => l.loadingSettings,
    DoingStep.other => l.loadingOther(d.host ?? ''),
  };

  String _detail(AppLocalizations l, Doing d) {
    final s = DateTime.now().difference(d.since).inSeconds;
    final got = d.received;
    return [
      ?d.request,
      if (d.request != null)
        got == null ? l.loadingNoAnswer : l.loadingReceived(got ~/ 1000),
      l.loadingSeconds(s),
    ].join(' · ');
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final theme = Theme.of(context);
    final soft = theme.colorScheme.onSurfaceVariant;
    // A few, not all: the first are what the others may wait for.
    final all = doings.take(3).toList();
    final slow = _seconds >= _explain;
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const LoadingIndicator(),
            if (_seconds >= _say) ...[
              const SizedBox(height: 16),
              Text(
                all.isEmpty ? l.loadingPage : _what(l, all.first),
                textAlign: TextAlign.center,
                style: theme.textTheme.bodyMedium?.copyWith(color: soft),
              ),
              if (slow)
                for (final d in all)
                  Padding(
                    padding: const EdgeInsets.only(top: 4),
                    child: Text(
                      _detail(l, d),
                      textAlign: TextAlign.center,
                      style: theme.textTheme.bodySmall?.copyWith(color: soft),
                    ),
                  ),
              if (slow && all.isEmpty)
                Text(
                  l.loadingSeconds(_seconds),
                  style: theme.textTheme.bodySmall?.copyWith(color: soft),
                ),
            ],
          ],
        ),
      ),
    );
  }
}
