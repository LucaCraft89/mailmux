import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/prefs/ui_prefs.dart';
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../live/live_events.dart';
import '../mail/inbox_tabs.dart';
import '../mail/tabs.dart';
import '../mail/thread_view.dart';
import '../theme/theme_settings.dart';
import 'ai.dart';

/// When the daily one is made, in minutes after midnight here. The server
/// only knows the moment of the next.
const _minutePath = ['ai', 'digestMinute'];

/// The next time it is [minute] o'clock.
DateTime nextAt(int minute, {DateTime? now}) {
  final n = now ?? DateTime.now();
  DateTime on(int day) =>
      DateTime(n.year, n.month, day, minute ~/ 60, minute % 60);
  final today = on(n.day);
  return today.isAfter(n) ? today : on(n.day + 1);
}

/// Null without a language model or on a server that predates digests.
final digestProvider = FutureProvider.autoDispose<DigestState?>((ref) async {
  if (ref.watch(aiProvider) == null) return null;
  ref.watch(liveEventsProvider.select((s) => s.revision));
  final api = ref.watch(apiProvider);
  final DigestState d;
  try {
    d = await api.digest();
  } on NotFoundException {
    return null;
  }
  if (d.making) {
    final t = Timer(const Duration(seconds: 5), ref.invalidateSelf);
    ref.onDispose(t.cancel);
  }
  return d;
});

/// Turns it off and forgets the last one, as when the user hides the model.
Future<void> forgetDigest(WidgetRef ref) async {
  final api = ref.read(apiProvider);
  try {
    await api.digestDailyOff();
    await api.digestClear();
  } on NotFoundException {
    // A server that predates it.
  }
}

/// "Your overview is ready" above the panes.
class DigestBanner extends ConsumerWidget {
  const DigestBanner({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final d = ref.watch(digestProvider).value;
    final show = d != null && !d.seen && !d.making && d.digest != null;
    return AnimatedSize(
      duration: const Duration(milliseconds: 250),
      child: !show
          ? const SizedBox(width: double.infinity)
          : MaterialBanner(
              key: const Key('banner.digest'),
              backgroundColor: cs.secondaryContainer,
              leading: Icon(
                Icons.auto_awesome_outlined,
                color: cs.onSecondaryContainer,
              ),
              content: Text(
                l.digestReady,
                style: TextStyle(color: cs.onSecondaryContainer),
              ),
              actions: [
                TextButton(
                  key: const Key('banner.digest.dismiss'),
                  onPressed: () async {
                    await ref.read(apiProvider).digestSeen();
                    ref.invalidate(digestProvider);
                  },
                  child: Text(l.digestLater),
                ),
                FilledButton.tonal(
                  key: const Key('banner.digest.open'),
                  onPressed: () => Navigator.of(context).push(
                    MaterialPageRoute<void>(
                      builder: (_) => const DigestScreen(),
                    ),
                  ),
                  child: Text(l.digestOpen),
                ),
              ],
            ),
    );
  }
}

/// The overview of new mail: what the model wrote, each line with the
/// conversations it is about, and what it left out.
class DigestScreen extends ConsumerStatefulWidget {
  const DigestScreen({super.key});

  @override
  ConsumerState<DigestScreen> createState() => _DigestScreenState();
}

class _DigestScreenState extends ConsumerState<DigestScreen> {
  int _days = 1;
  bool _busy = false;

  @override
  void initState() {
    super.initState();
    ref.listenManual(digestProvider, (_, next) {
      // Not while the page is being built.
      if (!next.isLoading) scheduleMicrotask(() => _came(next.value));
    }, fireImmediately: true);
  }

  void _came(DigestState? d) {
    if (d == null || !mounted) return;
    if (!d.seen && !d.making) {
      unawaited(ref.read(apiProvider).digestSeen().catchError((_) {}));
    }
    // The clocks changed, or the user is in another time zone.
    final ai = ref.read(aiProvider);
    final minute = ref.read(uiPrefsProvider).at(_minutePath);
    final at = d.nextAt?.toLocal();
    if (ai != null &&
        !_busy &&
        minute is int &&
        at != null &&
        at.hour * 60 + at.minute != minute) {
      unawaited(_daily(ai, minute));
    }
  }

  Future<void> _run(Future<void> Function() change) async {
    final l = context.l10n;
    final toasts = context.toasts;
    setState(() => _busy = true);
    try {
      await change();
    } on ApiException catch (e) {
      toasts.error(describeAiError(l, e));
    } finally {
      if (mounted) {
        setState(() => _busy = false);
        ref.invalidate(digestProvider);
      }
    }
  }

  Future<void> _write(AiStatus ai) async {
    if (!await mayAskAi(context, ref, ai, use: AiUse.digest) || !mounted) {
      return;
    }
    final lang = Localizations.localeOf(context).languageCode;
    await _run(
      () => ref
          .read(apiProvider)
          .digestAsk(days: _days, lang: lang, host: ai.host),
    );
  }

  Future<void> _daily(AiStatus ai, int minute) async {
    if (!await mayAskAi(context, ref, ai, use: AiUse.digest) || !mounted) {
      return;
    }
    final lang = Localizations.localeOf(context).languageCode;
    final prefs = ref.read(uiPrefsProvider.notifier);
    await _run(() async {
      await ref
          .read(apiProvider)
          .digestDaily(nextAt: nextAt(minute), lang: lang, host: ai.host);
      await prefs.set(_minutePath, minute);
    });
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final ai = ref.watch(aiProvider);
    return Scaffold(
      appBar: AppBar(title: Text(l.digestTitle)),
      body: ai == null
          ? Center(child: Text(l.featureNotOnServer))
          : ref
                .watch(digestProvider)
                .when(
                  skipLoadingOnReload: true,
                  loading: () => const Center(child: LoadingIndicator()),
                  error: (e, _) => Center(child: Text(describeError(l, e))),
                  data: (d) => d == null
                      ? Center(child: Text(l.featureNotOnServer))
                      : _page(context, ai, d),
                ),
    );
  }

  Widget _page(BuildContext context, AiStatus ai, DigestState d) {
    final l = context.l10n;
    final t = Theme.of(context);
    final locale = Localizations.localeOf(context).toLanguageTag();
    final digest = d.digest;
    final at = d.nextAt?.toLocal();
    final time = TimeOfDay(hour: at?.hour ?? 7, minute: at?.minute ?? 0);
    return Center(
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 720),
        child: ListView(
          padding: const EdgeInsets.all(16),
          children: [
            Wrap(
              spacing: 12,
              runSpacing: 12,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                SegmentedButton<int>(
                  key: const Key('digest.days'),
                  segments: [
                    ButtonSegment(value: 1, label: Text(l.digestDay)),
                    ButtonSegment(value: 7, label: Text(l.digestWeek)),
                  ],
                  selected: {_days},
                  onSelectionChanged: d.making
                      ? null
                      : (s) => setState(() => _days = s.first),
                ),
                FilledButton.icon(
                  key: const Key('digest.write'),
                  icon: const Icon(Icons.auto_awesome_outlined),
                  label: Text(l.digestWrite),
                  onPressed: d.making || _busy ? null : () => _write(ai),
                ),
              ],
            ),
            if (d.making)
              Padding(
                key: const Key('digest.making'),
                padding: const EdgeInsets.only(top: 16),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  spacing: 8,
                  children: [
                    const LinearProgressIndicator(),
                    Text(l.digestMaking),
                  ],
                ),
              ),
            if (d.error.isNotEmpty)
              Padding(
                padding: const EdgeInsets.only(top: 16),
                child: Text(
                  switch (d.error) {
                    'ai_changed' => l.digestModelChanged,
                    final e => describeAiError(l, AiException(e)),
                  },
                  key: const Key('digest.error'),
                  style: TextStyle(color: t.colorScheme.error),
                ),
              ),
            const SizedBox(height: 16),
            if (digest != null) ..._digest(context, d, digest, locale),
            const SizedBox(height: 8),
            Card.outlined(
              clipBehavior: Clip.antiAlias,
              child: Column(
                children: [
                  SwitchListTile(
                    key: const Key('digest.daily'),
                    secondary: const Icon(Icons.schedule),
                    title: Text(l.digestDaily),
                    subtitle: Text(l.digestDailyHint),
                    value: at != null,
                    onChanged: _busy
                        ? null
                        : (on) => on
                              ? _daily(ai, time.hour * 60 + time.minute)
                              : _run(ref.read(apiProvider).digestDailyOff),
                  ),
                  if (at != null)
                    ListTile(
                      key: const Key('digest.time'),
                      leading: const SizedBox(width: 24),
                      title: Text(l.digestTime),
                      trailing: Text(
                        time.format(context),
                        style: t.textTheme.titleMedium,
                      ),
                      onTap: () async {
                        final x = await showTimePicker(
                          context: context,
                          initialTime: time,
                        );
                        if (x != null && mounted) {
                          await _daily(ai, x.hour * 60 + x.minute);
                        }
                      },
                    ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }

  List<Widget> _digest(
    BuildContext context,
    DigestState d,
    Digest digest,
    String locale,
  ) {
    final l = context.l10n;
    final t = Theme.of(context);
    Widget heading(String s) => Padding(
      padding: const EdgeInsets.fromLTRB(4, 8, 4, 8),
      child: Text(s, style: t.textTheme.titleSmall),
    );
    final empty = digest.lines.isEmpty && digest.rest.isEmpty;
    return [
      heading(
        '${digest.days == 1 ? l.digestDay : l.digestDays(digest.days)}'
        ' · ${formatFullDate(d.madeAt, locale: locale)}',
      ),
      if (empty) Text(l.digestEmpty, key: const Key('digest.empty')),
      for (final (i, x) in digest.lines.indexed)
        NoteCard(
          key: Key('digest.line.$i'),
          text: x.text,
          warn: bringsItsOwn(x.text, ''),
          sources: [for (final s in x.about) MailSourceTile(s)],
        ),
      if (digest.rest.isNotEmpty) ...[
        heading(l.digestRest),
        Card.outlined(
          key: const Key('digest.rest'),
          clipBehavior: Clip.antiAlias,
          margin: const EdgeInsets.only(bottom: 8),
          child: Column(
            children: [for (final s in digest.rest) MailSourceTile(s)],
          ),
        ),
      ],
      if (digest.more > 0) Text(l.digestMore(digest.more)),
      if (digest.other.isNotEmpty)
        Padding(
          padding: const EdgeInsets.all(4),
          child: Text(
            l.digestOther(
              [
                for (final e in digest.other.entries)
                  '${tabName(l, e.key, ref.watch(ownTabsProvider))} ${e.value}',
              ].join(', '),
            ),
            key: const Key('digest.other'),
          ),
        ),
      if (digest.model.isNotEmpty)
        Padding(
          padding: const EdgeInsets.all(4),
          child: AiSource(
            AiStatus(model: digest.model, host: digest.host, own: digest.own),
          ),
        ),
    ];
  }
}

/// What the model wrote about some mail, and that mail.
class NoteCard extends StatelessWidget {
  const NoteCard({
    super.key,
    required this.text,
    required this.sources,
    this.warn = false,
  });
  final String text;
  final List<Widget> sources;

  /// It has a link or an account number from the mail.
  final bool warn;

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    return Card.filled(
      margin: const EdgeInsets.only(bottom: 8),
      clipBehavior: Clip.antiAlias,
      color: t.colorScheme.surfaceContainerHigh,
      shape: RoundedRectangleBorder(borderRadius: Corners.of(context, 16)),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 12, 16, 4),
            child: SelectableText(text, style: t.textTheme.bodyLarge),
          ),
          if (warn)
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 0, 16, 4),
              child: Text(
                context.l10n.aiRisky,
                style: const TextStyle(fontWeight: FontWeight.w600),
              ),
            ),
          ...sources,
        ],
      ),
    );
  }
}

void openMailSource(BuildContext context, DigestSource s) =>
    Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) => ThreadScreen(threadId: s.threadId, subject: s.subject),
      ),
    );

/// A conversation, to open.
class MailSourceTile extends StatelessWidget {
  const MailSourceTile(this.s, {super.key, this.date});
  final DigestSource s;
  final String? date;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    return ListTile(
      key: Key('digest.source.${s.threadId}'),
      dense: true,
      leading: s.suspicious
          ? Icon(Icons.gpp_maybe_outlined, color: cs.error)
          : const Icon(Icons.mail_outline),
      title: Text(
        s.subject.isEmpty ? l.noSubject : s.subject,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
      ),
      subtitle: Text(
        s.suspicious ? '${s.from} · ${l.digestSuspicious}' : s.from,
        maxLines: 2,
        overflow: TextOverflow.ellipsis,
      ),
      trailing: date == null ? null : Text(date!),
      onTap: () => openMailSource(context, s),
    );
  }
}
