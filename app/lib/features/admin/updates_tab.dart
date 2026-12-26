import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../core/widgets/guide_link.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../../core/widgets/loading.dart';

final adminUpdateProvider = FutureProvider.autoDispose<UpdateStatus>(
  (ref) => ref.watch(apiProvider).adminUpdate(),
);

/// Which version runs, whether there is a newer one, and installing it.
class UpdatesTab extends ConsumerStatefulWidget {
  const UpdatesTab({super.key});

  @override
  ConsumerState<UpdatesTab> createState() => _UpdatesTabState();
}

class _UpdatesTabState extends ConsumerState<UpdatesTab> {
  bool _busy = false;

  /// Asks again while an update runs. The server is away for a part of it.
  Timer? _poll;
  bool _away = false;

  @override
  void dispose() {
    _poll?.cancel();
    super.dispose();
  }

  void _watch(UpdateStatus s) {
    if (s.last?.status != 'running' || _poll != null) return;
    _poll = Timer.periodic(const Duration(seconds: 2), (_) => _ask());
  }

  bool _asking = false;

  Future<void> _ask() async {
    if (_asking) return;
    _asking = true;
    try {
      final s = await ref.read(apiProvider).adminUpdate();
      if (!mounted) return;
      setState(() => _away = false);
      if (s.last?.status != 'running') {
        _poll?.cancel();
        _poll = null;
      }
      ref.invalidate(adminUpdateProvider);
    } on ApiException {
      if (mounted) setState(() => _away = true);
    } finally {
      _asking = false;
    }
  }

  Future<void> _do(Future<UpdateStatus> Function() call) async {
    final l = context.l10n;
    final toasts = context.toasts;
    setState(() => _busy = true);
    try {
      await call();
      ref.invalidate(adminUpdateProvider);
    } on ApiException catch (e) {
      toasts.error(switch (e.message) {
        'update_running' => l.updateRunning,
        'update_nothing' || 'update_by_hand' => l.updateNothing,
        _ => describeError(l, e),
      });
      ref.invalidate(adminUpdateProvider);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _confirm(String action, String title, String body) async {
    final l = context.l10n;
    final sure = await showDialog<bool>(
      context: context,
      builder: (c) => AlertDialog(
        title: Text(title),
        content: SingleChildScrollView(child: Text(body)),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(c, false),
            child: Text(l.cancel),
          ),
          FilledButton(
            key: const Key('update.confirm'),
            onPressed: () => Navigator.pop(c, true),
            child: Text(action == 'update' ? l.updateInstall : l.updateBack),
          ),
        ],
      ),
    );
    if (sure == true && mounted) {
      await _do(() => ref.read(apiProvider).adminStartUpdate(action));
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final async = ref.watch(adminUpdateProvider);
    // What was known stays while the server restarts.
    final s = async.value;
    if (s == null) {
      if (async.hasError) {
        return Center(child: Text(describeError(l, async.error!)));
      }
      return const Loading();
    }
    _watch(s);
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final locale = Localizations.localeOf(context).toLanguageTag();
    final latest = s.latest;
    final last = s.last;
    final running = last?.status == 'running';
    return ListView(
      padding: const EdgeInsets.all(16),
      children: [
        if (running)
          Card.outlined(
            key: const Key('update.running'),
            child: Padding(
              padding: const EdgeInsets.all(16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    _step(l, _away ? 'start' : last!.step),
                    style: theme.textTheme.titleMedium,
                  ),
                  const SizedBox(height: 12),
                  const LinearProgressIndicator(),
                  const SizedBox(height: 12),
                  Text(l.updateRunningHint),
                ],
              ),
            ),
          )
        else if (last != null)
          _Result(last: last, current: s.current),
        Card.outlined(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              ListTile(
                leading: Icon(
                  latest == null
                      ? Icons.verified_outlined
                      : Icons.system_update_alt,
                  color: latest == null ? null : cs.primary,
                ),
                title: Text(
                  latest == null
                      ? 'Mailmux ${s.current}'
                      : l.updateAvailable(latest.version),
                ),
                subtitle: Text(
                  [
                    if (latest != null)
                      l.updateCurrent(s.current)
                    else if (s.checkedAt != null && !s.checkFailed)
                      l.updateNewest,
                    if (s.checkFailed) l.updateCheckFailed,
                    if (s.checkedAt case final at?)
                      l.updateChecked(formatFullDate(at, locale: locale)),
                    if (!s.checkDaily) l.updateCheckOff,
                  ].join('\n'),
                ),
              ),
              if (latest != null && latest.notes.trim().isNotEmpty)
                Padding(
                  padding: const EdgeInsets.fromLTRB(16, 0, 16, 8),
                  child: ConstrainedBox(
                    constraints: const BoxConstraints(maxHeight: 280),
                    child: SingleChildScrollView(
                      child: SelectableText(latest.notes.trim()),
                    ),
                  ),
                ),
              if (latest != null && s.install != 'button')
                Padding(
                  padding: const EdgeInsets.fromLTRB(16, 0, 16, 8),
                  child: switch (s.install) {
                    'docker' => _Command(
                      hint: l.updateDocker,
                      command: 'deploy/update.sh',
                    ),
                    'native' => _Command(
                      hint: l.updateNative,
                      command: 'sudo mailmux-update',
                    ),
                    _ => Text(l.updateOther),
                  },
                ),
              Padding(
                padding: const EdgeInsets.fromLTRB(16, 4, 16, 16),
                child: Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  children: [
                    if (latest != null && s.install == 'button')
                      FilledButton.icon(
                        key: const Key('update.install'),
                        onPressed: _busy || running
                            ? null
                            : () => _confirm(
                                'update',
                                l.updateInstallTitle(latest.version),
                                l.updateInstallBody,
                              ),
                        icon: const Icon(Icons.download),
                        label: Text(l.updateInstall),
                      ),
                    FilledButton.tonalIcon(
                      key: const Key('update.check'),
                      onPressed: _busy || running
                          ? null
                          : () => _do(
                              () => ref.read(apiProvider).adminCheckUpdate(),
                            ),
                      icon: const Icon(Icons.refresh),
                      label: Text(l.updateCheckNow),
                    ),
                    if (latest != null)
                      TextButton.icon(
                        onPressed: () => launchUrl(
                          Uri.parse(latest.url),
                          mode: LaunchMode.externalApplication,
                        ),
                        icon: const Icon(Icons.open_in_new),
                        label: Text(l.updateNotes),
                      ),
                    const GuideLink('install/updating'),
                  ],
                ),
              ),
            ],
          ),
        ),
        if (s.previous case final old? when !running)
          Padding(
            padding: const EdgeInsets.only(top: 16),
            child: Card.outlined(
              clipBehavior: Clip.antiAlias,
              child: ListTile(
                key: const Key('update.back'),
                leading: const Icon(Icons.settings_backup_restore),
                title: Text(l.updateBackTo(old)),
                subtitle: Text(l.updateBackHint),
                trailing: s.install == 'button'
                    ? TextButton(
                        key: const Key('update.rollback'),
                        onPressed: _busy
                            ? null
                            : () => _confirm(
                                'rollback',
                                l.updateBackTitle(old),
                                l.updateBackBody,
                              ),
                        child: Text(l.updateBack),
                      )
                    : null,
              ),
            ),
          ),
      ],
    );
  }
}

String _step(AppLocalizations l, String step) => switch (step) {
  'asked' || 'download' => l.updateStepDownload,
  'copy' => l.updateStepCopy,
  'install' => l.updateStepInstall,
  'rollback' => l.updateStepBack,
  _ => l.updateStepStart,
};

String _why(AppLocalizations l, String reason) => switch (reason) {
  'download' => l.updateWhyDownload,
  'checksum' => l.updateWhyChecksum,
  'space' || 'copy' => l.updateWhySpace,
  'database' => l.updateWhyDatabase,
  'up_to_date' || 'nothing' => l.updateNothing,
  'not_started' => l.updateWhyStart,
  _ => l.updateWhyOther,
};

/// How the last update went.
class _Result extends StatelessWidget {
  const _Result({required this.last, required this.current});
  final UpdateProgress last;
  final String current;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final locale = Localizations.localeOf(context).toLanguageTag();
    final (icon, color, title, text) = switch (last.status) {
      'done' => (
        Icons.check_circle_outline,
        cs.primary,
        last.step == 'rollback'
            ? l.updateWentBack(last.to)
            : l.updateDone(last.to),
        kIsWeb ? l.updateReload : null,
      ),
      'rolled_back' => (
        Icons.settings_backup_restore,
        cs.tertiary,
        l.updateRolledBack(last.to, last.from),
        l.updateRolledBackHint,
      ),
      _ => (Icons.error_outline, cs.error, l.updateFailed, _why(l, last.step)),
    };
    return Padding(
      padding: const EdgeInsets.only(bottom: 16),
      child: Card.outlined(
        key: Key('update.${last.status}'),
        child: ListTile(
          leading: Icon(icon, color: color),
          title: Text(title),
          subtitle: Text(
            [?text, formatFullDate(last.at, locale: locale)].join('\n'),
          ),
        ),
      ),
    );
  }
}

class _Command extends StatelessWidget {
  const _Command({required this.hint, required this.command});
  final String hint;
  final String command;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(hint),
        const SizedBox(height: 8),
        Material(
          color: cs.surfaceContainerHigh,
          borderRadius: BorderRadius.circular(8),
          child: Row(
            children: [
              const SizedBox(width: 12),
              Expanded(
                child: SelectableText(
                  command,
                  style: const TextStyle(fontFamily: 'monospace'),
                ),
              ),
              IconButton(
                key: const Key('update.copy'),
                tooltip: l.copy,
                icon: const Icon(Icons.copy),
                onPressed: () {
                  Clipboard.setData(ClipboardData(text: command));
                  context.toasts.show(l.copied);
                },
              ),
            ],
          ),
        ),
      ],
    );
  }
}
