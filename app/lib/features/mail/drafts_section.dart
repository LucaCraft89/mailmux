import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../core/offline/letters.dart';
import '../../core/offline/offline_cache.dart';
import '../../core/toast/toast.dart';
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

/// Something written that is only on this device yet; tapping reopens it.
class LetterTile extends ConsumerWidget {
  const LetterTile({super.key, required this.letter});
  final Letter letter;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final locale = Localizations.localeOf(context).toLanguageTag();
    final d = Draft.fromJson(letter.content);
    final to = [...d.to, ...d.cc, ...d.bcc];
    return ListTile(
      key: Key('letter.${letter.id}'),
      leading: Icon(
        letter.send ? Icons.schedule_send_outlined : Icons.edit_note_outlined,
      ),
      title: Text(
        to.isEmpty ? l.noRecipients : to.join(', '),
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
      ),
      subtitle: Text(
        [
          letter.send ? l.letterWaiting : l.draftKept,
          d.subject.isEmpty ? l.noSubject : d.subject,
        ].join(' · '),
        maxLines: 2,
        overflow: TextOverflow.ellipsis,
      ),
      trailing: Text(
        formatRelativeDate(letter.savedAt, locale: locale),
        style: Theme.of(context).textTheme.labelMedium,
      ),
      onTap: () {
        final taken = ref.read(offlineCacheProvider).letters.take(letter.id);
        if (taken == null) {
          context.toasts.show(l.alreadySending);
        } else {
          openComposer(context, ComposeDraft.fromLetter(taken));
        }
      },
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
