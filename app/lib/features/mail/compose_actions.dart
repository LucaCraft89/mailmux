import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_client.dart' show ForwardFiles;
import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../core/util/emails.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../auth/session_controller.dart';
import '../compose/compose_draft.dart';
import '../compose/compose_screen.dart';
import '../compose/format_default.dart';
import 'mail_controllers.dart';

/// The message Reply, Reply all and Forward act on from the conversation
/// toolbar: the newest one that is not a draft.
MessageRow? newestMessage(List<MessageRow> msgs) {
  for (final m in msgs.reversed) {
    if (!m.isDraft) return m;
  }
  return msgs.isEmpty ? null : msgs.last;
}

Future<String?> _bodyText(
  BuildContext context,
  WidgetRef ref,
  MessageRow msg,
  String? given,
) async {
  if (given != null) return given;
  try {
    return (await ref.read(messageBodyProvider(msg.id).future)).text;
  } on ApiException catch (e) {
    if (context.mounted) {
      context.toasts.error(describeError(context.l10n, e));
    }
    return null;
  }
}

/// The other address of the account that [msg] was written to, or from: the
/// answer comes from it. Null for the main one.
String? _writtenTo(WidgetRef ref, MessageRow msg) {
  final account = (ref.read(accountsProvider).value ?? const <Account>[])
      .where((a) => a.id == msg.accountId)
      .firstOrNull;
  if (account == null || account.aliases.isEmpty) return null;
  final mine = [
    msg.fromAddr,
    ...msg.toAddrs,
    ...msg.ccAddrs,
  ].map(bareAddress).where(account.isMe);
  final first = mine.firstOrNull;
  return account.aliases.contains(first) ? first : null;
}

/// Opens the composer with a reply (or reply-all) to [msg]. [bodyText] is
/// fetched when not given.
Future<void> replyToMessage(
  BuildContext context,
  WidgetRef ref,
  MessageRow msg, {
  required bool all,
  String? bodyText,
}) async {
  final text = await _bodyText(context, ref, msg, bodyText);
  if (text == null || !context.mounted) return;
  final l = context.l10n;
  final locale = Localizations.localeOf(context).toLanguageTag();
  final own = {
    for (final a in ref.read(accountsProvider).value ?? const <Account>[]) ...[
      a.email.toLowerCase(),
      ...a.aliases,
    ],
  };
  final draft = ComposeDraft.reply(
    msg: msg,
    bodyText: text,
    all: all,
    ownAddresses: own,
    from: _writtenTo(ref, msg),
    attribution: l.replyAttribution(
      formatFullDate(msg.date, locale: locale),
      msg.fromLabel,
    ),
    format: ref.read(defaultBodyFormatProvider),
  );
  await openComposer(context, draft);
}

/// Opens the composer with a forward of [msg]: its text under a
/// "Forwarded message" header and copies of its files, or with
/// [asAttachment] the whole original as an `.eml`.
Future<void> forwardMessage(
  BuildContext context,
  WidgetRef ref,
  MessageRow msg, {
  bool asAttachment = false,
  String? bodyText,
}) async {
  final l = context.l10n;
  final toasts = context.toasts;
  final text = asAttachment ? '' : await _bodyText(context, ref, msg, bodyText);
  if (text == null || !context.mounted) return;
  final ForwardFiles files;
  try {
    files = await ref
        .read(apiProvider)
        .forwardFiles(msg.id, asAttachment: asAttachment);
  } on ApiException catch (e) {
    toasts.error(describeError(l, e));
    return;
  }
  if (!context.mounted) return;
  if (files.skipped.isNotEmpty) {
    toasts.show(l.forwardSkipped(files.skipped.join(', ')));
  }
  if (files.infected.isNotEmpty) {
    toasts.error(l.forwardInfected(files.infected.join(', ')));
  }
  final locale = Localizations.localeOf(context).toLanguageTag();
  final from = msg.fromName.isEmpty
      ? msg.fromAddr
      : '${msg.fromName} <${msg.fromAddr}>';
  final draft = ComposeDraft.forward(
    msg: msg,
    from: _writtenTo(ref, msg),
    header: [
      l.forwardedMessage,
      l.forwardFrom(from),
      l.forwardDate(formatFullDate(msg.date, locale: locale)),
      l.forwardSubject(msg.subject),
      l.forwardTo(msg.toAddrs.join(', ')),
      if (msg.ccAddrs.isNotEmpty) l.forwardCc(msg.ccAddrs.join(', ')),
    ],
    bodyText: text,
    attachments: files.attachments,
    asAttachment: asAttachment,
    format: ref.read(defaultBodyFormatProvider),
  );
  await openComposer(context, draft);
}
