import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_client.dart' show ForwardFiles;
import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/push/device_push.dart' show UnsentReply;
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../auth/session_controller.dart';
import '../compose/compose_draft.dart';
import '../compose/compose_screen.dart';
import '../compose/format_default.dart';
import '../compose/quick_reply.dart';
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

Account? _accountOf(WidgetRef ref, MessageRow msg) =>
    (ref.read(accountsProvider).value ?? const <Account>[])
        .where((a) => a.id == msg.accountId)
        .firstOrNull;

/// Whether [msg] came encrypted and was opened for the user to read.
Future<bool> _cameEncrypted(WidgetRef ref, MessageRow msg) async {
  try {
    final body = await ref.read(messageBodyProvider(msg.id).future);
    return body.encryption?.opened ?? false;
  } on ApiException {
    return false; // then it has not been read either
  }
}

/// Opens the composer with a reply (or reply-all) to [msg]. [bodyText] is
/// fetched when not given. [unsent] is what the user has written already.
Future<void> replyToMessage(
  BuildContext context,
  WidgetRef ref,
  MessageRow msg, {
  required bool all,
  String? bodyText,
  UnsentReply? unsent,
}) async {
  final text = await _bodyText(context, ref, msg, bodyText);
  if (text == null || !context.mounted) return;
  final secret = await _cameEncrypted(ref, msg);
  if (!context.mounted) return;
  final l = context.l10n;
  if (secret) context.toasts.show(l.replyNotEncrypted);
  final locale = Localizations.localeOf(context).toLanguageTag();
  final draft = ComposeDraft.reply(
    msg: msg,
    bodyText: text,
    quotes: !secret,
    all: all,
    ownAddresses: ownAddresses(
      ref.read(accountsProvider).value ?? const <Account>[],
    ),
    from: writtenTo(_accountOf(ref, msg), msg),
    attribution: l.replyAttribution(
      formatFullDate(msg.date, locale: locale),
      msg.fromLabel,
    ),
    format: ref.read(defaultBodyFormatProvider),
  );
  await openComposer(
    context,
    unsent == null ? draft : draft.unsent(unsent.text, unsent.clientId),
  );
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
  if (!asAttachment && await _cameEncrypted(ref, msg)) {
    if (!context.mounted) return;
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(l.forwardDecryptedTitle),
        content: Text(l.forwardDecryptedBody),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: Text(l.cancel),
          ),
          FilledButton(
            key: const Key('forward.decrypted'),
            onPressed: () => Navigator.pop(context, true),
            child: Text(l.forward),
          ),
        ],
      ),
    );
    if (ok != true || !context.mounted) return;
  }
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
    from: writtenTo(_accountOf(ref, msg), msg),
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
