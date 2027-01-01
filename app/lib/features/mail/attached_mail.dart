import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../core/util/dates.dart';
import '../../core/widgets/loading.dart';
import '../shell/layout_prefs.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../theme/theme_settings.dart';
import 'attachments.dart';
import 'message_text.dart';

typedef _Which = (String id, bool images);

final _mailProvider = FutureProvider.autoDispose.family<AttachedMail, _Which>(
  (ref, w) => ref.watch(apiProvider).attachedMail(w.$1, images: w.$2),
);

/// A mail attached to a message, to read like any other. Its files and the
/// mail attached to it in turn open the same way: [id] is `message.part`.
class AttachedMailView extends ConsumerStatefulWidget {
  const AttachedMailView({super.key, required this.id});
  final String id;

  @override
  ConsumerState<AttachedMailView> createState() => _AttachedMailViewState();
}

class _AttachedMailViewState extends ConsumerState<AttachedMailView> {
  bool _images = false;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final cs = t.colorScheme;
    final plain = ref.watch(_mailProvider((widget.id, false)));
    final full = _images ? ref.watch(_mailProvider((widget.id, true))) : null;
    return plain.when(
      loading: () => const Loading(),
      error: (e, _) => Center(
        child: Padding(
          padding: const EdgeInsets.all(32),
          child: Text(describeError(l, e), textAlign: TextAlign.center),
        ),
      ),
      data: (plain) {
        final mail = full?.value ?? plain;
        final files = shownFiles(mail.attachments);
        final date = formatFullDate(
          mail.date,
          locale: Localizations.localeOf(context).toLanguageTag(),
        );
        final phone = isPhoneWidth(context);
        final side = phone ? 16.0 : 24.0;
        Widget padded(Widget child) => Padding(
          padding: EdgeInsets.fromLTRB(side, 0, side, 12),
          child: child,
        );
        final small = t.textTheme.bodySmall?.copyWith(
          color: cs.onSurfaceVariant,
        );
        return ListView(
          key: Key('attachedMail.${widget.id}'),
          padding: const EdgeInsets.symmetric(vertical: 16),
          children: [
            padded(
              SelectionArea(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  spacing: 4,
                  children: [
                    Text(
                      mail.subject.isEmpty ? l.noSubject : mail.subject,
                      style: t.textTheme.titleLarge,
                    ),
                    const SizedBox(height: 4),
                    for (final (label, people) in [
                      (l.detailsFrom, [?mail.from]),
                      (l.detailsTo, mail.to),
                      (l.detailsCc, mail.cc),
                    ])
                      if (people.isNotEmpty)
                        Text(
                          '$label: ${people.map(_who).join(', ')}',
                          style: t.textTheme.bodyMedium,
                        ),
                    if (mail.date != null) Text(date, style: small),
                  ],
                ),
              ),
            ),
            padded(
              Material(
                color: cs.surfaceContainerHigh,
                borderRadius: Corners.of(context, 12),
                child: Padding(
                  padding: const EdgeInsets.all(12),
                  child: Row(
                    children: [
                      Icon(
                        Icons.info_outline,
                        size: 18,
                        color: cs.onSurfaceVariant,
                      ),
                      const SizedBox(width: 8),
                      Expanded(child: Text(l.attachedMailHint, style: small)),
                    ],
                  ),
                ),
              ),
            ),
            if (mail.remoteContentBlocked)
              padded(
                Align(
                  alignment: AlignmentDirectional.centerStart,
                  child: TextButton.icon(
                    key: const Key('attachedMail.images'),
                    onPressed: full?.isLoading ?? false
                        ? null
                        : () => full == null
                              ? setState(() => _images = true)
                              : ref.invalidate(
                                  _mailProvider((widget.id, true)),
                                ),
                    icon: const Icon(
                      Icons.image_not_supported_outlined,
                      size: 18,
                    ),
                    label: Text(l.showImages),
                  ),
                ),
              ),
            Padding(
              padding: phone
                  ? EdgeInsets.zero
                  : EdgeInsets.symmetric(horizontal: side),
              child: MessageText(
                html: mail.html,
                text: mail.text,
                bleed: phone,
              ),
            ),
            if (files.isNotEmpty) ...[
              const SizedBox(height: 12),
              padded(
                AttachmentChips(
                  messageId: widget.id,
                  files: files,
                  scanned: mail.virusScan,
                ),
              ),
            ],
          ],
        );
      },
    );
  }

  static String _who(Person p) =>
      p.name.isEmpty ? p.address : '${p.name} <${p.address}>';
}
