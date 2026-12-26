import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../l10n/l10n.dart';
import '../mail/mail_view.dart';
import 'accounts_controller.dart';
import 'accounts_screen.dart';

/// How fast an import goes, by what was seen of it lately.
class ImportPace {
  /// Less says too little.
  static const _least = Duration(seconds: 30);
  static const _window = Duration(minutes: 10);

  final _seen = <(DateTime, int)>[];

  void add(DateTime now, int done) {
    // It started over.
    if (_seen.isNotEmpty && done < _seen.last.$2) _seen.clear();
    _seen.add((now, done));
    while (_seen.length > 2 && now.difference(_seen[1].$1) >= _window) {
      _seen.removeAt(0);
    }
  }

  /// The time left up to [total], null while that is unknown.
  Duration? left(int? total) {
    if (total == null || _seen.length < 2) return null;
    final (t0, d0) = _seen.first;
    final (t1, d1) = _seen.last;
    final took = t1.difference(t0);
    if (took < _least || d1 <= d0) return null;
    final rest = total - d1;
    if (rest <= 0) return Duration.zero;
    return took * (rest / (d1 - d0));
  }
}

/// The time left of each running import, by account.
final importLeftProvider = NotifierProvider<ImportLeft, Map<String, Duration>>(
  ImportLeft.new,
);

class ImportLeft extends Notifier<Map<String, Duration>> {
  final _paces = <String, ImportPace>{};

  @override
  Map<String, Duration> build() => const {};

  void saw(String accountId, ImportProgress p, {DateTime? now}) {
    final pace = _paces.putIfAbsent(accountId, ImportPace.new)
      ..add(now ?? DateTime.now(), p.done);
    final left = pace.left(p.total);
    state = {...state}..remove(accountId);
    if (left != null) state = {...state, accountId: left};
  }
}

String importLeftText(AppLocalizations l, Duration left) =>
    left < const Duration(minutes: 90)
    ? l.importLeftMinutes((left.inSeconds / 60).ceil().clamp(1, 90))
    : left < const Duration(hours: 36)
    ? l.importLeftHours((left.inMinutes / 60).round())
    : l.importLeftDays((left.inHours / 24).round());

/// "1,200 of 40,000 messages · about 2 hours left".
String importText(AppLocalizations l, ImportProgress p, Duration? left) => [
  p.total == null
      ? l.importProgressUnknown(p.done)
      : l.importProgress(p.done, p.total!),
  if (left != null) importLeftText(l, left),
].join(' · ');

final _closedProvider = NotifierProvider<_Closed, Set<String>>(_Closed.new);

/// Accounts whose import the user does not want to see until the next start.
class _Closed extends Notifier<Set<String>> {
  @override
  Set<String> build() => const {};
  void close(Iterable<String> ids) => state = {...state, ...ids};
}

/// Above the inbox while older mail of its accounts is still coming in.
class ImportLine extends ConsumerWidget {
  const ImportLine({super.key, required this.view});
  final MailView view;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final group = view.groupId == null
        ? null
        : ref.watch(accountGroupByIdProvider)[view.groupId]?.accountIds;
    final closed = ref.watch(_closedProvider);
    final running = [
      for (final a in ref.watch(accountsProvider).value ?? const <Account>[])
        if (!a.importDone &&
            a.status != AccountStatus.needsReauth &&
            a.status != AccountStatus.disabled &&
            (view.accountId == null || a.id == view.accountId) &&
            (group?.contains(a.id) ?? true) &&
            !closed.contains(a.id))
          a,
    ];
    if (view.folder != Folder.inbox || view.isSearch || running.isEmpty) {
      return const SizedBox(width: double.infinity);
    }
    final lefts = ref.watch(importLeftProvider);
    final sized = running.every((a) => a.importProgress.total != null);
    final all = ImportProgress(
      done: running.fold(0, (n, a) => n + a.importProgress.done),
      total: sized
          ? running.fold<int>(0, (n, a) => n + a.importProgress.total!)
          : null,
    );
    // They run at the same time: the slowest counts.
    final left = running.every((a) => lefts.containsKey(a.id))
        ? running.map((a) => lefts[a.id]!).reduce((a, b) => a > b ? a : b)
        : null;
    final small = Theme.of(context).textTheme.bodySmall;
    return InkWell(
      key: const Key('import.line'),
      onTap: () => Navigator.of(
        context,
      ).push(MaterialPageRoute<void>(builder: (_) => const AccountsScreen())),
      child: Padding(
        padding: const EdgeInsets.fromLTRB(20, 0, 8, 4),
        child: Row(
          children: [
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                spacing: 6,
                children: [
                  Text(
                    // The bar shows how far it is.
                    [
                      l.importingFrom(running.map((a) => a.label).join(', ')),
                      left != null
                          ? importLeftText(l, left)
                          : all.total != null
                          ? l.importCount(all.done, all.total!)
                          : null,
                    ].nonNulls.join(' · '),
                    style: small?.copyWith(color: cs.onSurfaceVariant),
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                  ),
                  LinearProgressIndicator(value: all.fraction),
                ],
              ),
            ),
            IconButton(
              key: const Key('import.close'),
              visualDensity: VisualDensity.compact,
              tooltip: l.close,
              icon: const Icon(Icons.close, size: 18),
              onPressed: () => ref
                  .read(_closedProvider.notifier)
                  .close(running.map((a) => a.id)),
            ),
          ],
        ),
      ),
    );
  }
}
