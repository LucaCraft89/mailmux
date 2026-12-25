import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import 'mail_controllers.dart';

/// "to Ann, Bob" under the sender of an open message. A tap shows everybody
/// it names, with buttons to copy, and how it arrived: beside the line on a
/// wide window, from below on a phone.
class RecipientsLine extends StatelessWidget {
  const RecipientsLine({super.key, required this.message});
  final MessageRow message;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final size = MediaQuery.sizeOf(context);
    final color = t.colorScheme.onSurfaceVariant;

    Widget line(VoidCallback onTap) => Tooltip(
      message: l.detailsShow,
      child: InkWell(
        key: Key('details.${message.id}'),
        borderRadius: BorderRadius.circular(8),
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.symmetric(vertical: 2),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Flexible(
                child: Text(
                  l.toRecipients(
                    [...message.toAddrs, ...message.ccAddrs].join(', '),
                  ),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: t.textTheme.bodySmall?.copyWith(color: color),
                ),
              ),
              Icon(Icons.arrow_drop_down, size: 20, color: color),
            ],
          ),
        ),
      ),
    );

    if (size.width < 600) {
      return line(
        () => showModalBottomSheet<void>(
          context: context,
          showDragHandle: true,
          isScrollControlled: true,
          builder: (context) => SafeArea(
            child: ConstrainedBox(
              constraints: BoxConstraints(maxHeight: size.height * 0.8),
              child: SingleChildScrollView(
                padding: const EdgeInsets.fromLTRB(16, 0, 8, 16),
                child: MessageDetails(message: message),
              ),
            ),
          ),
        ),
      );
    }
    return MenuAnchor(
      menuChildren: [
        Padding(
          padding: const EdgeInsets.fromLTRB(20, 8, 8, 8),
          child: SizedBox(width: 460, child: MessageDetails(message: message)),
        ),
      ],
      builder: (_, menu, _) =>
          line(() => menu.isOpen ? menu.close() : menu.open()),
    );
  }
}

class MessageDetails extends ConsumerWidget {
  const MessageDetails({super.key, required this.message});
  final MessageRow message;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final t = Theme.of(context);
    final cs = t.colorScheme;
    final locale = Localizations.localeOf(context).toLanguageTag();
    // An older server sends no details: then without the names.
    final d =
        ref.watch(messageBodyProvider(message.id)).value?.details ??
        MailDetails(
          from: Person(message.fromAddr, message.fromName),
          to: [for (final a in message.toAddrs) Person(a)],
          cc: [for (final a in message.ccAddrs) Person(a)],
        );
    final from = d.from ?? Person(message.fromAddr, message.fromName);

    Future<void> copy(String text) async {
      final toasts = context.toasts;
      await Clipboard.setData(ClipboardData(text: text));
      toasts.show(l.copied);
    }

    Widget copyButton(String text, String tip, {IconData icon = Icons.copy}) =>
        IconButton(
          key: Key('details.copy.$text'),
          tooltip: tip,
          icon: Icon(icon, size: 18),
          onPressed: () => copy(text),
        );

    Widget row(String label, Widget child) => Padding(
      padding: const EdgeInsets.symmetric(vertical: 2),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          SizedBox(
            width: 104,
            child: Padding(
              padding: const EdgeInsets.only(top: 6),
              child: Text(
                label,
                style: t.textTheme.bodyMedium?.copyWith(
                  color: cs.onSurfaceVariant,
                ),
              ),
            ),
          ),
          const SizedBox(width: 12),
          Expanded(child: child),
        ],
      ),
    );
    Widget text(String s, {IconData? icon}) => Padding(
      padding: const EdgeInsets.symmetric(vertical: 6),
      child: Row(
        children: [
          if (icon != null) ...[
            Icon(icon, size: 16, color: cs.onSurfaceVariant),
            const SizedBox(width: 6),
          ],
          Expanded(child: SelectableText(s, style: t.textTheme.bodyMedium)),
        ],
      ),
    );
    Widget person(Person p, {bool strong = false}) => Row(
      children: [
        Expanded(
          child: SelectableText.rich(
            TextSpan(
              children: [
                if (p.name.isNotEmpty) ...[
                  TextSpan(
                    text: p.name,
                    style: strong
                        ? const TextStyle(fontWeight: FontWeight.w700)
                        : null,
                  ),
                  const TextSpan(text: '  '),
                ],
                TextSpan(
                  text: p.address,
                  style: p.name.isEmpty
                      ? null
                      : TextStyle(color: cs.onSurfaceVariant),
                ),
              ],
            ),
            style: t.textTheme.bodyMedium,
          ),
        ),
        if (p.address.isNotEmpty) copyButton(p.address, l.detailsCopy),
      ],
    );
    Widget? people(String label, List<Person> who) {
      final all = [
        for (final p in who)
          if (p.address.isNotEmpty) p.address,
      ].join(', ');
      if (who.isEmpty) return null;
      return row(
        label,
        Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            for (final p in who) person(p),
            if (who.length > 1)
              TextButton.icon(
                key: Key('details.copyAll.$label'),
                onPressed: () => copy(all),
                icon: const Icon(Icons.copy_all, size: 18),
                label: Text(l.detailsCopyAll),
              ),
          ],
        ),
      );
    }

    final answersElsewhere = d.replyTo.any(
      (p) => p.address.toLowerCase() != from.address.toLowerCase(),
    );
    return Column(
      key: const Key('details'),
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        row(l.detailsFrom, person(from, strong: true)),
        if (answersElsewhere) ?people(l.detailsReplyTo, d.replyTo),
        ?people(l.detailsTo, d.to),
        ?people(l.detailsCc, d.cc),
        ?people(l.detailsBcc, d.bcc),
        if (message.date != null)
          row(
            l.detailsDate,
            text(formatFullDate(message.date, locale: locale)),
          ),
        if (message.subject.isNotEmpty)
          row(l.detailsSubject, text(message.subject)),
        if (d.mailedBy case final by?) row(l.detailsMailedBy, text(by)),
        if (d.signedBy case final by?) row(l.detailsSignedBy, text(by)),
        if (d.tls case final tls?)
          row(
            l.detailsSecurity,
            text(
              tls ? l.detailsTls : l.detailsNoTls,
              icon: tls ? Icons.lock_outline : Icons.no_encryption_outlined,
            ),
          ),
      ],
    );
  }
}
