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

/// [msg] as opened; null if it cannot be, then it has not been read either.
Future<MessageBody?> _opened(WidgetRef ref, MessageRow msg) async {
  try {
    return await ref.read(messageBodyProvider(msg.id).future);
  } on ApiException {
    return null;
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
  final body = await _opened(ref, msg);
  if (!context.mounted) return;
  final l = context.l10n;
  final locale = Localizations.localeOf(context).toLanguageTag();
  final draft = ComposeDraft.reply(
    msg: msg,
    replyTo: body?.details?.replyTo ?? const [],
    bodyText: text,
    encryption: body?.encryption?.ifOpened,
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

final _formatted = RegExp('<(img|table|font)[ >]', caseSensitive: false);

/// Opens the composer with a copy of a message the user sent. With [to], for
/// those who did not get it.
Future<void> sendAgain(
  BuildContext context,
  WidgetRef ref,
  String messageId, {
  List<String>? to,
}) async {
  final l = context.l10n;
  final toasts = context.toasts;
  try {
    final api = ref.read(apiProvider);
    final draft = await api.sendAgain(messageId, to: to);
    if (!context.mounted) return;
    await openComposer(context, ComposeDraft.fromDraft(draft));
  } on ApiException catch (e) {
    toasts.error(describeError(l, e));
  }
}

/// Goes on with a draft that another mail program saved.
Future<void> continueDraft(
  BuildContext context,
  WidgetRef ref,
  MessageRow msg,
  MessageBody body,
) async {
  final l = context.l10n;
  final toasts = context.toasts;
  final Draft draft;
  try {
    draft = await ref.read(apiProvider).draftOfMessage(msg.id);
  } on ApiException catch (e) {
    toasts.error(describeError(l, e));
    return;
  }
  if (!context.mounted) return;
  if (_formatted.hasMatch(body.html ?? '')) toasts.show(l.draftPlain);
  await openComposer(context, ComposeDraft.fromDraft(draft));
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
  final encryption = asAttachment
      ? null
      : (await _opened(ref, msg))?.encryption?.ifOpened;
  if (!context.mounted) return;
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
      l.forwardSubject(encryption?.subject ?? msg.subject),
      l.forwardTo(msg.toAddrs.join(', ')),
      if (msg.ccAddrs.isNotEmpty) l.forwardCc(msg.ccAddrs.join(', ')),
    ],
    bodyText: text,
    attachments: files.attachments,
    asAttachment: asAttachment,
    encryption: encryption,
    format: ref.read(defaultBodyFormatProvider),
  );
  await openComposer(context, draft);
}

/// As much as a message can carry, see the server's `MAX_UPLOAD_BYTES`.
const _maxForwardBytes = 25 * 1024 * 1024;

/// So many messages at most go along with one.
const maxForwardMessages = 50;

/// The messages of [threads] that a forward of them all carries, oldest
/// first in each: every one once, no drafts, and what was thrown away or is
/// spam only where a conversation has nothing else.
List<MessageRow> messagesToForward(List<List<MessageRow>> threads) {
  bool gone(MessageRow m) =>
      m.mailboxes.isNotEmpty &&
      m.mailboxes.every((b) => b.startsWith('trash:') || b.startsWith('spam:'));
  final seen = <String>{};
  return [
    for (final t in threads)
      for (final m
          in t.every((m) => m.isDraft || gone(m))
              ? t
              : t.where((m) => !gone(m)))
        if (!m.isDraft && seen.add(m.messageIdHdr ?? m.id)) m,
  ];
}

/// Opens the composer with every message of [threadIds] as an `.eml`.
Future<void> forwardConversations(
  BuildContext context,
  WidgetRef ref,
  List<String> threadIds,
) async {
  final l = context.l10n;
  final toasts = context.toasts;
  final api = ref.read(apiProvider);
  const key = Key('forward.many');
  final busy = toasts.show(
    l.forwardPreparing,
    key: key,
    tone: ToastTone.progress,
    sticky: true,
  );
  final List<MessageRow> msgs;
  final files = <Attachment>[];
  final skipped = <String>[], infected = <String>[];
  try {
    final threads = <List<MessageRow>>[];
    for (var i = 0; i < threadIds.length; i += 6) {
      threads.addAll(
        await Future.wait(threadIds.skip(i).take(6).map(api.thread)),
      );
    }
    msgs = messagesToForward(threads);
    if (msgs.length > maxForwardMessages) {
      toasts.error(l.forwardTooMany(maxForwardMessages), key: key);
      return;
    }
    var size = 0;
    for (final m in msgs) {
      final f = await api.forwardFiles(m.id, asAttachment: true);
      skipped.addAll(f.skipped);
      infected.addAll(f.infected);
      for (final a in f.attachments) {
        if (size + a.size > _maxForwardBytes) {
          skipped.add(a.filename);
        } else {
          size += a.size;
          files.add(a);
        }
      }
    }
  } on ApiException catch (e) {
    toasts.error(describeError(l, e), key: key);
    return;
  }
  toasts.dismiss(busy);
  if (skipped.isNotEmpty) toasts.show(l.forwardSkipped(skipped.join(', ')));
  if (infected.isNotEmpty) {
    toasts.error(l.forwardInfected(infected.join(', ')));
  }
  if (files.isEmpty || !context.mounted) return;
  ref.read(threadSelectionProvider.notifier).clear();
  // From the account they are all in, else from the usual one.
  final accounts = {for (final m in msgs) m.accountId};
  final from = {for (final m in msgs) writtenTo(_accountOf(ref, m), m)};
  await openComposer(
    context,
    ComposeDraft(
      accountId: accounts.length == 1 ? accounts.single : null,
      from: accounts.length == 1 && from.length == 1 ? from.single : null,
      // Of several subjects none is the right one.
      subject: threadIds.length == 1 && msgs.isNotEmpty
          ? ComposeDraft.forwardSubject(msgs.first.subject)
          : '',
      attachments: files,
      format: ref.read(defaultBodyFormatProvider),
    ),
  );
}
