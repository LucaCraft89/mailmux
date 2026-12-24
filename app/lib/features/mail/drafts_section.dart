import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../compose/compose_draft.dart';
import '../compose/compose_screen.dart';
import 'approvals.dart';

/// Section heading in the Drafts folder ("Mailmux drafts", "From your
/// accounts").
class DraftsHeading extends StatelessWidget {
  const DraftsHeading(this.text, {super.key});
  final String text;

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 12, 16, 4),
      child: Text(
        text,
        style: t.textTheme.labelLarge?.copyWith(color: t.colorScheme.primary),
      ),
    );
  }
}

/// One Mailmux draft; tapping reopens it in the composer.
class MailmuxDraftTile extends ConsumerWidget {
  const MailmuxDraftTile({super.key, required this.draft});
  final Draft draft;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final t = Theme.of(context);
    final locale = Localizations.localeOf(context).toLanguageTag();
    final to = [...draft.to, ...draft.cc, ...draft.bcc];
    final snippet = draft.text.trim().replaceAll(RegExp(r'\s+'), ' ');
    return ListTile(
      key: Key('draft.${draft.id}'),
      leading: Icon(
        draft.askedBy == null
            ? Icons.edit_note_outlined
            : Icons.approval_outlined,
      ),
      title: Text(
        to.isEmpty ? l.noRecipients : to.join(', '),
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
      ),
      subtitle: Text(
        [
          if (draft.askedBy case final a?) l.approvalFrom(a),
          draft.subject.isEmpty ? l.noSubject : draft.subject,
          if (snippet.isNotEmpty) snippet,
        ].join(' · '),
        maxLines: 2,
        overflow: TextOverflow.ellipsis,
      ),
      trailing: draft.updatedAt == null
          ? null
          : Text(
              formatRelativeDate(draft.updatedAt, locale: locale),
              style: t.textTheme.labelMedium,
            ),
      onTap: () => draft.askedBy == null
          ? openComposer(context, ComposeDraft.fromDraft(draft))
          : reviewMessage(context, draft),
    );
  }
}
