import 'dart:convert';

import 'package:flutter/widgets.dart';

import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import 'html_document.dart';
import 'html_view_io.dart'
    if (dart.library.js_interop) 'html_view_web.dart'
    as impl;

bool get canPrintMail => impl.canPrint;

/// Opens the print window of the browser or of Android with a message on its
/// own.
Future<void> printMessage(
  BuildContext context,
  MessageRow message,
  MessageBody body,
) async {
  final l = context.l10n;
  final toasts = context.toasts;
  const escape = HtmlEscape();
  String line(String s) => '<div>${escape.convert(s)}</div>';
  final from = message.fromName.isEmpty
      ? message.fromAddr
      : '${message.fromName} <${message.fromAddr}>';
  final locale = Localizations.localeOf(context).toLanguageTag();
  final ok = await impl.printDocument(
    buildSandboxedDocument(
      '<h2 style="margin:0 0 8px">${escape.convert(message.subject)}</h2>'
      '<b>${escape.convert(from)}</b>'
      '${line(formatFullDate(message.date, locale: locale))}'
      '${line(l.toRecipients([...message.toAddrs, ...message.ccAddrs].join(', ')))}'
      '<hr style="margin:12px 0">'
      '${body.html ?? '<div style="white-space:pre-wrap">${escape.convert(body.text)}</div>'}',
    ),
    message.subject.trim().isEmpty ? 'Mailmux' : message.subject.trim(),
  );
  if (!ok) toasts.error(l.errorUnexpected);
}
