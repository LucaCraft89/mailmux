import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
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
    final cs = Theme.of(context).colorScheme;
    final locale = Localizations.localeOf(context).toLanguageTag();
    return Padding(
      key: const Key('readBy'),
      padding: const EdgeInsets.only(bottom: 8),
      child: Row(
        children: [
          Icon(
            Icons.mark_email_read_outlined,
            size: 18,
            color: cs.onSurfaceVariant,
          ),
          const SizedBox(width: 8),
          Expanded(
            child: Text(
              [
                for (final r in readers)
                  l.readBy(r.reader, formatFullDate(r.at, locale: locale)),
              ].join('\n'),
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
