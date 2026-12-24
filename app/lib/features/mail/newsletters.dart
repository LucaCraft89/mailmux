import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/widgets/sender_avatar.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../auth/session_controller.dart';
import 'mail_controllers.dart';
import 'senders.dart';
import 'unsubscribe.dart';

final newslettersProvider =
    FutureProvider.autoDispose<({int days, List<Newsletter> list})>(
      (ref) => ref.watch(apiProvider).newsletters(),
    );

/// Every sender one can unsubscribe from, the most frequent first.
class NewslettersScreen extends ConsumerWidget {
  const NewslettersScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final several = ref.watch(accountByIdProvider).length > 1;
    return Scaffold(
      appBar: AppBar(title: Text(l.newsletters)),
      body: ref
          .watch(newslettersProvider)
          .when(
            skipLoadingOnRefresh: true,
            loading: () => const Center(child: LoadingIndicator()),
            error: (e, _) => Center(
              child: Padding(
                padding: const EdgeInsets.all(24),
                child: Text(
                  e is NotFoundException
                      ? l.featureNotOnServer
                      : describeError(l, e),
                ),
              ),
            ),
            data: (n) => Center(
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 760),
                child: ListView.builder(
                  padding: const EdgeInsets.only(bottom: 24),
                  itemCount: n.list.length + 1,
                  itemBuilder: (context, i) => i == 0
                      ? Padding(
                          padding: const EdgeInsets.all(16),
                          child: Text(
                            n.list.isEmpty
                                ? l.newslettersNone(n.days)
                                : l.newslettersIntro(n.days),
                            style: Theme.of(context).textTheme.bodyMedium
                                ?.copyWith(color: cs.onSurfaceVariant),
                          ),
                        )
                      : _Row(n.list[i - 1], showAccount: several),
                ),
              ),
            ),
          ),
    );
  }
}

class _Row extends ConsumerWidget {
  const _Row(this.n, {required this.showAccount});
  final Newsletter n;
  final bool showAccount;

  void _show(BuildContext context, WidgetRef ref) {
    ref
        .read(selectedViewProvider.notifier)
        .search('from:${n.address}', everywhere: true, byMeaning: false);
    Navigator.of(context).popUntil((r) => r.isFirst);
  }

  Future<void> _unsubscribe(BuildContext context, WidgetRef ref) async {
    final way = unsubscribeWay(n.way);
    if (way == null) return;
    await unsubscribeFrom(
      context,
      ref,
      messageId: n.messageId,
      accountId: n.accountId,
      address: n.address,
      name: n.label,
      way: way,
    );
    if (context.mounted) ref.invalidate(newslettersProvider);
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final locale = Localizations.localeOf(context).toString();
    final at = n.unsubscribedAt;
    final date = at == null
        ? ''
        : DateFormat.yMMMd(locale).format(at.toLocal());
    final can = unsubscribeWay(n.way) != null;
    final account = showAccount
        ? ref.watch(accountByIdProvider)[n.accountId]?.label
        : null;
    return ListTile(
      key: Key('newsletter.${n.accountId}.${n.address}'),
      leading: SenderAvatar(address: n.address, name: n.name),
      title: Text(n.label, maxLines: 1, overflow: TextOverflow.ellipsis),
      subtitle: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (n.name.isNotEmpty)
            Text(n.address, maxLines: 1, overflow: TextOverflow.ellipsis),
          if (account != null)
            Text(account, maxLines: 1, overflow: TextOverflow.ellipsis),
          Text(l.newsletterCount(n.messages, n.read)),
          if (at != null)
            Text(
              n.accepted
                  ? l.newsletterAccepted(date)
                  : l.newsletterStarted(date),
              style: TextStyle(color: cs.primary),
            ),
          if (n.stillWrites)
            Text(l.newsletterStillWrites, style: TextStyle(color: cs.error)),
        ],
      ),
      onTap: () => _show(context, ref),
      trailing: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          if (can && at == null)
            IconButton(
              key: Key('newsletter.unsubscribe.${n.address}'),
              tooltip: l.unsubscribe,
              icon: const Icon(Icons.unsubscribe_outlined),
              onPressed: () => _unsubscribe(context, ref),
            ),
          PopupMenuButton<String>(
            key: Key('newsletter.more.${n.address}'),
            tooltip: l.moreActions,
            onSelected: (v) async {
              switch (v) {
                case 'show':
                  _show(context, ref);
                case 'unsubscribe':
                  await _unsubscribe(context, ref);
                case 'block':
                  await blockSender(context, ref, n.address);
                  if (context.mounted) ref.invalidate(newslettersProvider);
              }
            },
            itemBuilder: (_) => [
              PopupMenuItem(value: 'show', child: Text(l.newsletterShow)),
              if (can)
                PopupMenuItem(value: 'unsubscribe', child: Text(l.unsubscribe)),
              PopupMenuItem(value: 'block', child: Text(l.block)),
            ],
          ),
        ],
      ),
    );
  }
}
