import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../live/live_events.dart';
import '../theme/theme_settings.dart' show Corners;
import 'mail_controllers.dart';

/// The sender asks for a read receipt: nothing is sent unless the user
/// says so.
class ReceiptRequestCard extends ConsumerStatefulWidget {
  const ReceiptRequestCard({
    super.key,
    required this.message,
    required this.to,
  });
  final MessageRow message;

  /// Who gets it.
  final String to;

  @override
  ConsumerState<ReceiptRequestCard> createState() => _ReceiptRequestCardState();
}

class _ReceiptRequestCardState extends ConsumerState<ReceiptRequestCard> {
  bool _busy = false;

  Future<void> _answer(bool send) async {
    final l = context.l10n;
    final toasts = context.toasts;
    final m = widget.message;
    final subject = m.subject.isEmpty ? l.noSubject : m.subject;
    setState(() => _busy = true);
    try {
      await ref
          .read(apiProvider)
          .answerReceipt(
            m.id,
            send: send,
            subject: l.receiptSubject(subject),
            text: l.receiptText(subject),
          );
      if (send) toasts.show(l.receiptSent);
      if (mounted) ref.invalidate(messageBodyProvider(m.id));
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final id = widget.message.id;
    return Padding(
      key: Key('receipt.$id'),
      padding: const EdgeInsets.only(bottom: 8),
      child: Material(
        color: cs.surfaceContainerHigh,
        borderRadius: Corners.of(context, 12),
        child: Padding(
          padding: const EdgeInsetsDirectional.fromSTEB(12, 8, 8, 4),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Row(
                children: [
                  Icon(
                    Icons.mark_email_read_outlined,
                    size: 18,
                    color: cs.onSurfaceVariant,
                  ),
                  const SizedBox(width: 8),
                  Expanded(child: Text(l.receiptAsked(widget.to))),
                ],
              ),
              OverflowBar(
                alignment: MainAxisAlignment.end,
                children: [
                  TextButton(
                    key: Key('receipt.no.$id'),
                    onPressed: _busy ? null : () => _answer(false),
                    child: Text(l.receiptIgnore),
                  ),
                  TextButton(
                    key: Key('receipt.send.$id'),
                    onPressed: _busy ? null : () => _answer(true),
                    child: Text(l.receiptSend),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Under a message of the user: who confirmed to have read it.
class ReadByLine extends StatelessWidget {
  const ReadByLine({super.key, required this.readers});
  final List<ReadBy> readers;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final locale = Localizations.localeOf(context).toLanguageTag();
    return _SentLine(
      key: const Key('readBy'),
      icon: Icons.mark_email_read_outlined,
      text: [
        for (final r in readers)
          l.readBy(r.reader, formatFullDate(r.at, locale: locale)),
      ].join('\n'),
    );
  }
}

/// How a message that was sent with a picture for it fares; asked again when
/// something changes on the server.
final _opensProvider = FutureProvider.autoDispose.family<SentOpens?, String>((
  ref,
  id,
) {
  ref.watch(liveEventsProvider.select((s) => s.revision));
  return ref.watch(apiProvider).opens(id);
});

IconData opensIcon(String state) => switch (state) {
  'opened' => Icons.visibility,
  'auto' => Icons.smart_toy_outlined,
  _ => Icons.visibility_off_outlined,
};

String opensLabel(AppLocalizations l, String state) => switch (state) {
  'opened' => l.trackOpenedShort,
  'auto' => l.trackAutoShort,
  _ => l.trackNone,
};

/// Under a message of the user: whether it was opened, as far as can be told.
class OpensLine extends ConsumerWidget {
  const OpensLine({super.key, required this.messageId, required this.opens});
  final String messageId;

  /// What the message said when it was loaded.
  final SentOpens opens;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final locale = Localizations.localeOf(context).toLanguageTag();
    String at(DateTime? d) => formatFullDate(d, locale: locale);
    final o = ref.watch(_opensProvider(messageId)).value ?? opens;
    return _SentLine(
      key: const Key('opens'),
      icon: opensIcon(o.state),
      text: switch (o.state) {
        'opened' => [
          switch (o.openedBy) {
            'gmail' => l.trackOpenedIn(at(o.openedAt), 'Gmail'),
            'yahoo' => l.trackOpenedIn(at(o.openedAt), 'Yahoo Mail'),
            _ => l.trackOpened(at(o.openedAt)),
          },
          if (o.count > 1) l.trackAgain(at(o.lastOpenedAt), o.count),
        ].join('\n'),
        'auto' => l.trackAuto(at(o.autoAt), switch (o.autoBy) {
          'apple' => 'Apple Mail',
          'gmail' => 'Gmail',
          _ => l.trackFilter,
        }),
        _ => l.trackNone,
      },
    );
  }
}

class _SentLine extends StatelessWidget {
  const _SentLine({super.key, required this.icon, required this.text});
  final IconData icon;
  final String text;

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: Row(
        children: [
          Icon(icon, size: 18, color: cs.onSurfaceVariant),
          const SizedBox(width: 8),
          Expanded(
            child: Text(
              text,
              maxLines: 10,
              overflow: TextOverflow.ellipsis,
              style: Theme.of(context).textTheme.bodySmall
                  ?.copyWith(color: cs.onSurfaceVariant),
            ),
          ),
        ],
      ),
    );
  }
}
