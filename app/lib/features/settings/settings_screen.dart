import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:qr_flutter/qr_flutter.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../theme/theme_controller.dart';
import 'push_settings.dart';
import '../theme/theme_settings.dart';

final sessionsProvider = FutureProvider.autoDispose<List<SessionInfo>>(
  (ref) => ref.watch(apiProvider).sessions(),
);

class SettingsScreen extends ConsumerWidget {
  const SettingsScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final user = ref.watch(currentUserProvider);
    return Scaffold(
      appBar: AppBar(title: Text(l.settings)),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 760),
          child: ListView(
            padding: const EdgeInsets.all(16),
            children: [
              if (user != null)
                ListTile(
                  leading: CircleAvatar(
                    child: Text(
                      user.displayName.isEmpty
                          ? '?'
                          : user.displayName[0].toUpperCase(),
                    ),
                  ),
                  title: Text(
                    user.displayName.isEmpty ? user.email : user.displayName,
                  ),
                  subtitle: Text(user.email),
                ),
              _Section(title: l.appearance, child: const ThemeSettingsPanel()),
              _Section(
                title: l.notifications,
                child: const NotificationsPanel(),
              ),
              _Section(title: l.security, child: const _TotpPanel()),
              _Section(title: l.sessions, child: const _SessionsPanel()),
              const SizedBox(height: 16),
              Center(
                child: FilledButton.tonalIcon(
                  key: const Key('settings.logout'),
                  onPressed: () async {
                    Navigator.of(context).popUntil((r) => r.isFirst);
                    await ref.read(sessionProvider.notifier).logout();
                  },
                  icon: const Icon(Icons.logout),
                  label: Text(l.logout),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _Section extends StatelessWidget {
  const _Section({required this.title, required this.child});
  final String title;
  final Widget child;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(top: 16),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(4, 0, 4, 8),
          child: Text(title, style: Theme.of(context).textTheme.titleMedium),
        ),
        Card.outlined(
          child: Padding(padding: const EdgeInsets.all(16), child: child),
        ),
      ],
    ),
  );
}

class ThemeSettingsPanel extends ConsumerWidget {
  const ThemeSettingsPanel({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final s = ref.watch(themeSettingsProvider);
    final ctrl = ref.read(themeSettingsProvider.notifier);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(l.themeMode, style: Theme.of(context).textTheme.labelLarge),
        const SizedBox(height: 8),
        SegmentedButton<ThemeMode>(
          key: const Key('theme.mode'),
          segments: [
            ButtonSegment(
              value: ThemeMode.system,
              icon: const Icon(Icons.brightness_auto),
              label: Text(l.themeSystem),
            ),
            ButtonSegment(
              value: ThemeMode.light,
              icon: const Icon(Icons.light_mode),
              label: Text(l.themeLight),
            ),
            ButtonSegment(
              value: ThemeMode.dark,
              icon: const Icon(Icons.dark_mode),
              label: Text(l.themeDark),
            ),
          ],
          selected: {s.themeMode},
          onSelectionChanged: (v) =>
              ctrl.update((t) => t.copyWith(themeMode: v.first)),
        ),
        const SizedBox(height: 16),
        Text(l.seedColor, style: Theme.of(context).textTheme.labelLarge),
        const SizedBox(height: 8),
        Wrap(
          spacing: 8,
          runSpacing: 8,
          children: [
            for (final c in seedChoices)
              Tooltip(
                message: '#${(c & 0xFFFFFF).toRadixString(16).padLeft(6, '0')}',
                child: InkResponse(
                  onTap: () => ctrl.update((t) => t.copyWith(seedColor: c)),
                  radius: 24,
                  child: Container(
                    width: 36,
                    height: 36,
                    decoration: BoxDecoration(
                      color: Color(c),
                      shape: BoxShape.circle,
                      border: Border.all(
                        width: 3,
                        color: s.seedColor == c
                            ? Theme.of(context).colorScheme.onSurface
                            : Colors.transparent,
                      ),
                    ),
                    child: s.seedColor == c
                        ? const Icon(Icons.check, color: Colors.white, size: 18)
                        : null,
                  ),
                ),
              ),
          ],
        ),
        const SizedBox(height: 16),
        Text(l.density, style: Theme.of(context).textTheme.labelLarge),
        const SizedBox(height: 8),
        SegmentedButton<AppDensity>(
          segments: [
            ButtonSegment(
              value: AppDensity.comfortable,
              label: Text(l.densityComfortable),
            ),
            ButtonSegment(
              value: AppDensity.standard,
              label: Text(l.densityStandard),
            ),
            ButtonSegment(
              value: AppDensity.compact,
              label: Text(l.densityCompact),
            ),
          ],
          selected: {s.density},
          onSelectionChanged: (v) =>
              ctrl.update((t) => t.copyWith(density: v.first)),
        ),
        const SizedBox(height: 8),
        SwitchListTile(
          contentPadding: EdgeInsets.zero,
          title: Text(l.expressiveStyle),
          subtitle: Text(l.expressiveStyleHint),
          value: s.expressive,
          onChanged: (v) => ctrl.update((t) => t.copyWith(expressive: v)),
        ),
      ],
    );
  }
}

class _TotpPanel extends ConsumerWidget {
  const _TotpPanel();

  Future<void> _enroll(BuildContext context, WidgetRef ref) async {
    final l = context.l10n;
    try {
      final e = await ref.read(apiProvider).beginTotp();
      if (!context.mounted) return;
      final ok = await showDialog<bool>(
        context: context,
        builder: (_) => _TotpDialog(enrollment: e),
      );
      if (ok == true) {
        await ref.read(sessionProvider.notifier).refreshMe();
        if (context.mounted) {
          ScaffoldMessenger.of(context)
              .showSnackBar(SnackBar(content: Text(l.totpEnabled)));
        }
      }
    } on ApiException catch (e) {
      if (context.mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(SnackBar(content: Text(describeError(l, e))));
      }
    }
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final user = ref.watch(currentUserProvider);
    final enabled = user?.totpEnabled ?? false;
    return Row(
      children: [
        Icon(
          enabled ? Icons.verified_user : Icons.shield_outlined,
          color: enabled ? Theme.of(context).colorScheme.primary : null,
        ),
        const SizedBox(width: 16),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(l.totpTitle, style: Theme.of(context).textTheme.titleSmall),
              Text(
                enabled ? l.totpOn : l.totpOff,
                style: Theme.of(context).textTheme.bodySmall,
              ),
            ],
          ),
        ),
        if (!enabled)
          FilledButton.tonal(
            key: const Key('totp.enable'),
            onPressed: () => _enroll(context, ref),
            child: Text(l.totpEnable),
          ),
      ],
    );
  }
}

class _TotpDialog extends ConsumerStatefulWidget {
  const _TotpDialog({required this.enrollment});
  final TotpEnrollment enrollment;

  @override
  ConsumerState<_TotpDialog> createState() => _TotpDialogState();
}

class _TotpDialogState extends ConsumerState<_TotpDialog> {
  final _code = TextEditingController();
  String? _error;
  bool _busy = false;

  @override
  void dispose() {
    _code.dispose();
    super.dispose();
  }

  Future<void> _confirm() async {
    final l = context.l10n;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await ref
          .read(apiProvider)
          .confirmTotp(
            secret: widget.enrollment.secret,
            code: _code.text.trim(),
          );
      if (mounted) Navigator.pop(context, true);
    } on ApiException catch (e) {
      setState(
        () => _error = e is BadRequestException || e is UnauthorizedException
            ? l.totpCodeInvalid
            : describeError(l, e),
      );
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    return AlertDialog(
      title: Text(l.totpEnrollTitle),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(l.totpEnrollBody),
            const SizedBox(height: 16),
            Container(
              color: Colors.white,
              padding: const EdgeInsets.all(8),
              child: QrImageView(
                data: widget.enrollment.otpauthUri,
                size: 200,
                backgroundColor: Colors.white,
              ),
            ),
            const SizedBox(height: 8),
            SelectableText(
              widget.enrollment.secret,
              style: const TextStyle(fontFamily: 'monospace'),
            ),
            TextButton.icon(
              onPressed: () => Clipboard.setData(
                ClipboardData(text: widget.enrollment.secret),
              ),
              icon: const Icon(Icons.copy, size: 16),
              label: Text(l.copy),
            ),
            const SizedBox(height: 8),
            TextField(
              controller: _code,
              keyboardType: TextInputType.number,
              maxLength: 8,
              decoration: InputDecoration(
                labelText: l.totpCodeLabel,
                errorText: _error,
              ),
              onSubmitted: (_) => _confirm(),
            ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context, false),
          child: Text(l.cancel),
        ),
        FilledButton(
          onPressed: _busy ? null : _confirm,
          child: Text(l.verifyButton),
        ),
      ],
    );
  }
}

class _SessionsPanel extends ConsumerWidget {
  const _SessionsPanel();

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final locale = Localizations.localeOf(context).toLanguageTag();
    final async = ref.watch(sessionsProvider);
    return async.when(
      loading: () => const Center(child: CircularProgressIndicator()),
      error: (e, _) => Text(describeError(l, e)),
      data: (list) => Column(
        children: [
          for (final s in list)
            ListTile(
              contentPadding: EdgeInsets.zero,
              leading: Icon(s.current ? Icons.smartphone : Icons.devices_other),
              title: Text(s.deviceName),
              subtitle: Text(
                '${s.current ? '${l.thisDevice} · ' : ''}${l.lastSeen(formatFullDate(s.lastSeen ?? s.createdAt, locale: locale))}',
              ),
              trailing: TextButton(
                onPressed: () async {
                  try {
                    await ref.read(apiProvider).revokeSession(s.id);
                    if (s.current) {
                      if (context.mounted) {
                        Navigator.of(context).popUntil((r) => r.isFirst);
                      }
                      await ref.read(sessionProvider.notifier).expire();
                    } else {
                      ref.invalidate(sessionsProvider);
                    }
                  } on ApiException catch (e) {
                    if (context.mounted) {
                      ScaffoldMessenger.of(context).showSnackBar(
                        SnackBar(content: Text(describeError(l, e))),
                      );
                    }
                  }
                },
                child: Text(l.revoke),
              ),
            ),
        ],
      ),
    );
  }
}
