import 'dart:convert';

import '../../core/api/models.dart';
import '../../core/offline/letters.dart';
import '../../core/util/emails.dart';
import 'body_editor.dart' show PickedFile;
import 'outgoing.dart';

/// Initial composer content. Built for new mail, reply and reply-all.
class ComposeDraft {
  const ComposeDraft({
    this.accountId,
    this.from,
    this.remindDays,
    this.askReceipt = false,
    this.trackOpens = false,
    this.draftOf,
    this.encrypt = false,
    this.secret = false,
    this.openSubject,
    this.to = const [],
    this.cc = const [],
    this.bcc = const [],
    this.subject = '',
    this.body = '',
    this.inReplyToMessage,
    this.thread,
    this.draftId,
    this.revision,
    this.format,
    this.attachments = const [],
    this.files = const [],
    this.letter,
    this.sign = true,
    this.quoted = false,
    this.replaces = const [],
    this.written = '',
  });

  /// Reopens something the server does not have yet.
  factory ComposeDraft.fromLetter(Letter letter) {
    final d = Draft.fromJson(letter.content);
    return ComposeDraft(
      accountId: d.accountId,
      from: d.from,
      remindDays: d.remindDays,
      askReceipt: d.askReceipt,
      trackOpens: d.trackOpens,
      draftOf: d.draftOf,
      encrypt: d.encrypt,
      to: d.to,
      cc: d.cc,
      bcc: d.bcc,
      subject: d.subject,
      body: d.source ?? d.text,
      inReplyToMessage: d.inReplyToMessage,
      draftId: letter.draftId,
      revision: letter.revision,
      format: BodyFormat.parse(d.format),
      attachments: d.attachments,
      letter: letter,
      sign: false,
    );
  }

  /// Reopens a saved Mailmux draft.
  factory ComposeDraft.fromDraft(Draft d) => ComposeDraft(
    accountId: d.accountId,
    from: d.from,
    remindDays: d.remindDays,
    askReceipt: d.askReceipt,
    trackOpens: d.trackOpens,
    draftOf: d.draftOf,
    encrypt: d.encrypt,
    to: d.to,
    cc: d.cc,
    bcc: d.bcc,
    subject: d.subject,
    body: d.source ?? d.text,
    inReplyToMessage: d.inReplyToMessage,
    draftId: d.id,
    revision: d.revision,
    // Drafts from before formats were plain text.
    format: BodyFormat.parse(d.format),
    attachments: d.attachments,
    sign: false,
  );

  /// A queued message taken back from the outbox.
  factory ComposeDraft.fromRequest(SendRequest r) => ComposeDraft(
    accountId: r.accountId,
    from: r.from,
    remindDays: r.remindDays,
    askReceipt: r.askReceipt,
    trackOpens: r.trackOpens,
    draftOf: r.draftOf,
    encrypt: r.encrypt,
    to: r.to,
    cc: r.cc,
    bcc: r.bcc,
    subject: r.subject,
    body: r.source ?? r.text,
    inReplyToMessage: r.inReplyToMessage,
    format: BodyFormat.parse(r.format),
    attachments: r.attachments,
    sign: false,
  );

  /// The composer adds the account's signature: not to what was written
  /// before, which has it already or had it taken out.
  final bool sign;

  /// [body] is the original message; the signature goes above it.
  final bool quoted;

  /// What it was called when sending it was tried before, without knowing how
  /// that went: the server then does not send it twice.
  final List<String> replaces;

  /// What the user has written already, above [body].
  final String written;

  /// This answer with [text] in it, tried before as [clientId].
  ComposeDraft unsent(String text, String clientId) => ComposeDraft(
    accountId: accountId,
    from: from,
    to: to,
    cc: cc,
    subject: subject,
    encrypt: encrypt,
    secret: secret,
    openSubject: openSubject,
    written: writtenText(text, format ?? BodyFormat.markdown),
    body: body,
    inReplyToMessage: inReplyToMessage,
    thread: thread,
    format: format,
    quoted: quoted,
    replaces: [clientId],
  );

  /// Set when this is kept on the device only.
  final Letter? letter;

  final String? accountId;

  /// One of the account's other addresses to write from.
  final String? from;

  /// Bring it up again if nobody has answered after this many days.
  final int? remindDays;

  /// Ask the recipients to confirm that they read it.
  final bool askReceipt;

  /// Put a picture in that tells when it is opened.
  final bool trackOpens;

  /// The draft from another mail program this goes on with.
  final String? draftOf;

  /// Encrypt to the keys of all recipients, and sign.
  final bool encrypt;

  /// [body] is text that came encrypted: it does not go out in the open
  /// without a word.
  final bool secret;

  /// With [secret]: the subject to use when this is not encrypted.
  final String? openSubject;
  final List<String> to;
  final List<String> cc;
  final List<String> bcc;
  final String subject;
  final String body;
  final String? inReplyToMessage;

  /// The conversation this was started from.
  final String? thread;

  /// Set when editing a saved Mailmux draft, with the revision it was at.
  final String? draftId;
  final int? revision;

  /// How [body] is written; null for the user's default (new mail).
  final BodyFormat? format;
  final List<Attachment> attachments;

  /// Attached when the composer opens.
  final List<PickedFile> files;

  /// `Re:` once, case-insensitively (also recognises Italian `R:`).
  static String replySubject(String s) {
    final t = s.trim();
    if (RegExp(r'^(re|r|aw|sv)\s*:', caseSensitive: false).hasMatch(t)) {
      return t;
    }
    return 'Re: $t';
  }

  /// [quote] for an HTML body: the original text escaped, never as markup.
  static String quoteHtml(String attribution, String text) {
    const esc = HtmlEscape(HtmlEscapeMode.element);
    final lines = text.trimRight().split('\n').map(esc.convert).join('<br>\n');
    return '<p><br></p>\n<p>${esc.convert(attribution)}</p>\n'
        '<blockquote>\n$lines\n</blockquote>\n';
  }

  static String quote(String text) => text
      .trimRight()
      .split('\n')
      .map((l) => l.isEmpty ? '>' : '> $l')
      .join('\n');

  /// Reply (or reply-all) to [msg]. [ownAddresses] are the user's account
  /// addresses, removed from the recipients. [attribution] is the localised
  /// "On `date`, `name` wrote:" line. [format] is the user's default; the
  /// quote is written in it. With [encryption], the message came encrypted
  /// and the answer will be too. [replyTo] is where the sender wants answers.
  factory ComposeDraft.reply({
    required MessageRow msg,
    List<Person> replyTo = const [],
    required String bodyText,
    required bool all,
    required Set<String> ownAddresses,
    String? from,
    required String attribution,
    MailEncryption? encryption,
    BodyFormat format = BodyFormat.markdown,
  }) {
    final own = ownAddresses.map((a) => a.toLowerCase()).toSet();
    final fromMe = own.contains(msg.fromAddr.toLowerCase());
    final to = <String>[];
    final cc = <String>[];
    void addTo(List<String> list, String a) {
      final b = bareAddress(a);
      if (b.isEmpty || own.contains(b)) return;
      if (to.any((x) => bareAddress(x) == b) ||
          cc.any((x) => bareAddress(x) == b)) {
        return;
      }
      list.add(a);
    }

    if (fromMe) {
      // Replying to our own sent mail goes to its original recipients.
      for (final a in msg.toAddrs) {
        addTo(to, a);
      }
    }
    // The form of a web site writes as the user, to the user.
    if (to.isEmpty) {
      for (final p in replyTo) {
        addTo(to, p.address);
      }
    }
    if (to.isEmpty) addTo(to, msg.fromAddr);
    if (all) {
      for (final a in [if (!fromMe) ...msg.toAddrs, ...msg.ccAddrs]) {
        addTo(cc, a);
      }
    }
    final quoted = '\n\n$attribution\n${quote(bodyText)}\n';
    return ComposeDraft(
      accountId: msg.accountId,
      from: from,
      to: to,
      cc: cc,
      subject: replySubject(encryption?.subject ?? msg.subject),
      encrypt: encryption != null,
      secret: encryption != null,
      openSubject: encryption == null ? null : replySubject(msg.subject),
      body: switch (format) {
        BodyFormat.html => quoteHtml(attribution, bodyText),
        _ => quoted,
      },
      format: format,
      inReplyToMessage: msg.id,
      thread: msg.threadId,
      quoted: true,
    );
  }

  /// A forward (also when reopened from a saved draft): threaded to the
  /// original, with a `Fwd:` subject.
  bool get isForward =>
      inReplyToMessage != null &&
      RegExp(r'^(fwd|fw)\s*:', caseSensitive: false).hasMatch(subject.trim());

  /// `Fwd:` once, case-insensitively (also recognises `Fw:`).
  static String forwardSubject(String s) {
    final t = s.trim();
    if (RegExp(r'^(fwd|fw)\s*:', caseSensitive: false).hasMatch(t)) return t;
    return 'Fwd: $t';
  }

  /// Forward of [msg], to recipients the user picks. [header] is the
  /// localised "Forwarded message" block (separator line, then From, Date,
  /// Subject, To lines); [bodyText] is the original's text, kept editable.
  /// With [asAttachment] the body starts empty and [attachments] holds the
  /// original as an `.eml`. Threading headers are kept, so the sent copy
  /// joins the conversation.
  factory ComposeDraft.forward({
    required MessageRow msg,
    String? from,
    required List<String> header,
    required String bodyText,
    required List<Attachment> attachments,
    bool asAttachment = false,
    MailEncryption? encryption,
    BodyFormat format = BodyFormat.markdown,
  }) {
    final String body;
    if (asAttachment) {
      body = '';
    } else if (format == BodyFormat.html) {
      const esc = HtmlEscape(HtmlEscapeMode.element);
      String lines(Iterable<String> ls) => ls.map(esc.convert).join('<br>\n');
      body =
          '<p><br></p>\n<p>${lines(header)}</p>\n'
          '<p>${lines(bodyText.trimRight().split('\n'))}</p>\n';
    } else {
      // Markdown needs hard line breaks to keep the header lines apart.
      final sep = format == BodyFormat.markdown ? '  \n' : '\n';
      body = '\n\n${header.join(sep)}\n\n${bodyText.trimRight()}\n';
    }
    return ComposeDraft(
      accountId: msg.accountId,
      from: from,
      subject: forwardSubject(encryption?.subject ?? msg.subject),
      encrypt: encryption != null,
      secret: encryption != null,
      openSubject: encryption == null ? null : forwardSubject(msg.subject),
      body: body,
      format: format,
      inReplyToMessage: msg.id,
      thread: msg.threadId,
      attachments: attachments,
      quoted: !asAttachment,
    );
  }
}
