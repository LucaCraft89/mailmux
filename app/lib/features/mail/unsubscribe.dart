import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../compose/compose_draft.dart';
import '../compose/compose_screen.dart';

enum UnsubscribeKind { oneClick, mail, page }

/// How a message lets its reader unsubscribe: in one click if the sender
/// takes that, else by email, else on a web page. Null when it does not.
({UnsubscribeKind kind, Uri uri})? unsubscribeWay(ListUnsubscribe? u) {
  if (u == null) return null;
  final uris = [for (final s in u.uris) ?Uri.tryParse(s.trim())];
  Uri? first(bool Function(Uri) ok) => uris.where(ok).firstOrNull;
  final https = first((x) => x.scheme == 'https' && x.host.isNotEmpty);
  if (u.oneClick && https != null) {
    return (kind: UnsubscribeKind.oneClick, uri: https);
  }
  final mail = first((x) => x.scheme == 'mailto' && x.path.contains('@'));
  if (mail != null) return (kind: UnsubscribeKind.mail, uri: mail);
  final page = https ?? first((x) => x.scheme == 'http' && x.host.isNotEmpty);
  return page == null ? null : (kind: UnsubscribeKind.page, uri: page);
}

/// The email a `mailto:` address asks for.
ComposeDraft unsubscribeDraft(Uri mailto, String accountId) {
  String part(String s) {
    try {
      return Uri.decodeComponent(s);
    } on ArgumentError {
      return s;
    }
  }

  // Not queryParameters: in mailto a plus sign is a plus sign.
  final q = <String, String>{
    for (final p in mailto.query.split('&'))
      if (p.contains('='))
        p.substring(0, p.indexOf('=')).toLowerCase(): part(
          p.substring(p.indexOf('=') + 1),
        ),
  };
  return ComposeDraft(
    accountId: accountId,
    to: [
      for (final a in part(mailto.path).split(','))
        if (a.trim().isNotEmpty) a.trim(),
    ],
    subject: q['subject'] ?? 'unsubscribe',
    body: q['body'] ?? '',
    sign: false, // a program reads it
  );
}

/// Asks, then unsubscribes from the sender of the message.
Future<void> unsubscribeFrom(
  BuildContext context,
  WidgetRef ref, {
  required String messageId,
  required String accountId,
  required String address,
  required String name,
  required ({UnsubscribeKind kind, Uri uri}) way,
}) async {
  final l = context.l10n;
  final toasts = context.toasts;
  final api = ref.read(apiProvider);
  final ok = await showDialog<bool>(
    context: context,
    builder: (context) => AlertDialog(
      title: Text(l.unsubscribeTitle(name)),
      content: Text(switch (way.kind) {
        UnsubscribeKind.oneClick => l.unsubscribeOneClick,
        UnsubscribeKind.mail => l.unsubscribeByMail,
        UnsubscribeKind.page => l.unsubscribeByPage(way.uri.host),
      }),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(false),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('unsubscribe.confirm'),
          onPressed: () => Navigator.of(context).pop(true),
          child: Text(switch (way.kind) {
            UnsubscribeKind.oneClick => l.unsubscribe,
            UnsubscribeKind.mail => l.unsubscribeWrite,
            UnsubscribeKind.page => l.unsubscribeOpenPage,
          }),
        ),
      ],
    ),
  );
  if (ok != true || !context.mounted) return;
  if (way.kind != UnsubscribeKind.oneClick) {
    // Only a note for the list of newsletters.
    api.unsubscribeStarted(accountId, address).ignore();
  }
  switch (way.kind) {
    case UnsubscribeKind.oneClick:
      try {
        await api.unsubscribe(messageId);
        toasts.show(l.unsubscribeDone(name));
      } on UpstreamException {
        toasts.error(l.unsubscribeFailed);
      } on ApiException catch (e) {
        toasts.error(describeError(l, e));
      }
    case UnsubscribeKind.mail:
      await openComposer(context, unsubscribeDraft(way.uri, accountId));
    case UnsubscribeKind.page:
      if (!await launchUrl(way.uri, mode: LaunchMode.externalApplication)) {
        toasts.error(l.errorUnexpected);
      }
  }
}
