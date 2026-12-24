import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';

int _offsetHere() => DateTime.now().timeZoneOffset.inMinutes;

/// Null on a server that predates them. The server does not know the user's
/// time zone: while the app is open this tells it when the clocks change or
/// the user is somewhere else.
final quietHoursProvider = FutureProvider.autoDispose<QuietHours?>((ref) async {
  final api = ref.watch(apiProvider);
  QuietHours q;
  try {
    q = await api.quietHours() ?? const QuietHours();
    if (q.on && q.utcOffset != _offsetHere()) {
      q = q.copyWith(utcOffset: _offsetHere());
      await api.setQuietHours(q);
    }
  } on NotFoundException {
    return null;
  }
  if (q.on && ref.mounted) {
    final t = Timer.periodic(const Duration(minutes: 10), (_) {
      if (_offsetHere() != q.utcOffset) ref.invalidateSelf();
    });
    ref.onDispose(t.cancel);
  }
  return q;
});

/// Settings: when notifications wait.
class QuietHoursPanel extends ConsumerStatefulWidget {
  const QuietHoursPanel({super.key});

  @override
  ConsumerState<QuietHoursPanel> createState() => _QuietHoursPanelState();
}

class _QuietHoursPanelState extends ConsumerState<QuietHoursPanel> {
  QuietHours? _saving;

  Future<void> _set(QuietHours q) async {
    final l = context.l10n;
    final toasts = context.toasts;
    setState(() => _saving = q);
    try {
      await ref
          .read(apiProvider)
          .setQuietHours(q.copyWith(utcOffset: _offsetHere()));
      if (mounted) {
        ref.invalidate(quietHoursProvider);
        await ref.read(quietHoursProvider.future);
      }
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
    if (mounted) setState(() => _saving = null);
  }

  Future<void> _pick(int minute, QuietHours Function(int) change) async {
    final x = await showTimePicker(
      context: context,
      initialTime: TimeOfDay(hour: minute ~/ 60, minute: minute % 60),
    );
    if (x == null || !mounted) return;
    final q = change(x.hour * 60 + x.minute);
    if (q.starts == q.ends) {
      context.toasts.error(context.l10n.quietSame);
      return;
    }
    await _set(q);
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final q = _saving ?? ref.watch(quietHoursProvider).value;
    if (q == null) return const SizedBox.shrink();
    final busy = _saving != null;
    Widget time(String key, String title, int minute, VoidCallback pick) =>
        ListTile(
          key: Key(key),
          contentPadding: EdgeInsets.zero,
          title: Text(title),
          trailing: Text(
            TimeOfDay(hour: minute ~/ 60, minute: minute % 60).format(context),
            style: Theme.of(context).textTheme.titleMedium,
          ),
          onTap: busy ? null : pick,
        );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        SwitchListTile(
          key: const Key('quiet.on'),
          contentPadding: EdgeInsets.zero,
          title: Text(l.quietHours),
          subtitle: Text(l.quietHoursHint),
          value: q.on,
          onChanged: busy ? null : (on) => _set(q.copyWith(on: on)),
        ),
        if (q.on) ...[
          time(
            'quiet.starts',
            l.quietFrom,
            q.starts,
            () => _pick(q.starts, (m) => q.copyWith(starts: m)),
          ),
          time(
            'quiet.ends',
            l.quietTo,
            q.ends,
            () => _pick(q.ends, (m) => q.copyWith(ends: m)),
          ),
          SwitchListTile(
            key: const Key('quiet.weekends'),
            contentPadding: EdgeInsets.zero,
            title: Text(l.quietWeekends),
            value: q.weekends,
            onChanged: busy ? null : (on) => _set(q.copyWith(weekends: on)),
          ),
        ],
      ],
    );
  }
}
