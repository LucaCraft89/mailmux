import 'package:intl/date_symbol_data_local.dart';

import '../../core/api/api_client.dart';
import '../../core/api/models.dart';
import '../../core/prefs/ui_prefs.dart';
import '../../core/util/dates.dart';
import '../../core/util/emails.dart';
import '../../l10n/gen/app_localizations.dart';
import 'compose_draft.dart';
import 'format_default.dart';
import 'outbox.dart';
import 'outgoing.dart';
import 'signature.dart';

/// Whether an answer to [address] would reach anybody.
bool takesReplies(String address) =>
    address.contains('@') &&
    !RegExp(
      r'^(.*[._+-])?(no|not|non|do-?not|donot)[._-]?(reply|respond|rispondere)([._+-].*)?@',
      caseSensitive: false,
    ).hasMatch(address.trim());

/// The other address of [account] that [msg] was written to, or from: the
/// answer comes from it. Null for the main one.
String? writtenTo(Account? account, MessageRow msg) {
  if (account == null || account.aliases.isEmpty) return null;
  final first = [
    msg.fromAddr,
    ...msg.toAddrs,
    ...msg.ccAddrs,
  ].map(bareAddress).where(account.isMe).firstOrNull;
  return account.aliases.contains(first) ? first : null;
}

/// The user's own addresses, which no answer goes to.
Set<String> ownAddresses(Iterable<Account> accounts) => {
  for (final a in accounts) ...[a.email.toLowerCase(), ...a.aliases],
};

/// Answers a message without the composer, but as it would: from the address
/// the message was for, with the signature, the quoted original and the
/// time to take it back. Asked again with the same [clientId], it is still
/// sent once. [get] is how to ask the server.
Future<void> sendQuickReply(
  MailmuxApi api, {
  required String threadId,
  required String messageId,
  required String text,
  required String clientId,
  required AppLocalizations l,
  required Future<T> Function<T>(Future<T> Function() ask) get,
}) async {
  final (thread, body, accounts, me, doc) = await (
    get(() => api.thread(threadId)),
    get(() => api.message(messageId)),
    get(api.accounts),
    get(api.me),
    get(api.prefs),
  ).wait;
  final msg = thread.firstWhere((m) => m.id == messageId);
  final account = accounts.firstWhere((a) => a.id == msg.accountId);
  final from = writtenTo(account, msg);
  final prefs = UiPrefs(doc: doc.doc);
  final format = DefaultBodyFormatController.of(prefs);
  await initializeDateFormatting(l.localeName);
  final draft = ComposeDraft.reply(
    msg: msg,
    replyTo: body.details?.replyTo ?? const [],
    bodyText: body.text,
    encryption: body.encryption?.ifOpened,
    all: false,
    ownAddresses: ownAddresses(accounts),
    from: from,
    attribution: l.replyAttribution(
      formatFullDate(msg.date, locale: l.localeName),
      msg.fromLabel,
    ),
    format: format,
  );
  final signature = signatureBlock(
    fillSignature(
      signatureOf(
        (k) => prefs.at(['signatures', k]),
        account,
        from,
      ).pick(reply: true),
      account: account.copyWith(email: from),
      userName: me.displayName,
      locale: l.localeName,
    ),
    format,
    aboveQuote: draft.quoted,
  );
  final source = '${writtenText(text, format)}$signature${draft.body}';
  final out = renderOutgoing(source, format, const []);
  await get(
    () => api.send(
      SendRequest(
        accountId: account.id,
        from: from,
        to: draft.to,
        subject: draft.subject,
        text: out.text,
        html: out.html,
        encrypt: draft.encrypt,
        inReplyToMessage: msg.id,
        format: format.name,
        source: format == BodyFormat.plain ? null : source,
      ),
      delaySecs: UndoSendController.of(prefs),
      clientId: clientId,
    ),
  );
}
