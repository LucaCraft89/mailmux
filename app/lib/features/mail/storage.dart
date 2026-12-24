import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../auth/session_controller.dart';
import '../compose/body_editor.dart' show formatSize;
import '../live/live_events.dart';
import '../shell/home_shell.dart' show folderIcon, folderLabel;
import 'mail_controllers.dart';
import 'mail_view.dart';
import 'thread_actions.dart';
import 'thread_view.dart';

final storageProvider =
    FutureProvider.autoDispose<
      ({List<StorageUse> accounts, List<LargeThread> largest})
    >((ref) {
      // Mail that comes, goes, or comes back with Undo.
      ref.watch(liveEventsProvider.select((s) => s.revision));
      return ref.watch(apiProvider).storage();
    });

final quotaProvider = FutureProvider.autoDispose
    .family<({int used, int limit})?, String>(
      (ref, id) => ref.watch(apiProvider).quota(id),
    );

/// How full the accounts are, and the largest conversations to delete.
class StorageScreen extends ConsumerStatefulWidget {
  const StorageScreen({super.key});

  @override
  ConsumerState<StorageScreen> createState() => _StorageScreenState();
}

class _StorageScreenState extends ConsumerState<StorageScreen> {
  final _picked = <String>{};
  bool _busy = false;

  Future<void> _delete(List<LargeThread> picked) async {
    setState(() => _busy = true);
    await runThreadAction(
      context,
      ref,
      threadIds: [for (final t in picked) t.id],
      op: ThreadOp.trash,
    );
    if (!mounted) return;
    ref.invalidate(storageProvider);
    setState(() {
      _busy = false;
      _picked.clear();
    });
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final muted = t.textTheme.bodyMedium?.copyWith(
      color: t.colorScheme.onSurfaceVariant,
    );
    final async = ref.watch(storageProvider);
    final picked = [
      for (final x in async.value?.largest ?? const <LargeThread>[])
        if (_picked.contains(x.id)) x,
    ];
    return Scaffold(
      appBar: AppBar(title: Text(l.storage)),
      floatingActionButton: picked.isEmpty
          ? null
          : FloatingActionButton.extended(
              key: const Key('storage.delete'),
              onPressed: _busy ? null : () => _delete(picked),
              icon: const Icon(Icons.delete_outline),
              label: Text(
                l.storageDelete(
                  picked.length,
                  formatSize(picked.fold(0, (n, x) => n + x.bytes)),
                ),
              ),
            ),
      body: async.when(
        skipLoadingOnRefresh: true,
        skipLoadingOnReload: true,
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
        data: (s) => Center(
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 760),
            child: CustomScrollView(
              slivers: [
                SliverPadding(
                  padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
                  sliver: SliverList.list(
                    children: [
                      for (final a in s.accounts) _AccountCard(a),
                      const SizedBox(height: 16),
                      Text(l.storageLargest, style: t.textTheme.titleMedium),
                      const SizedBox(height: 4),
                      Text(
                        s.largest.isEmpty ? l.threadListEmpty : l.storageHint,
                        style: muted,
                      ),
                    ],
                  ),
                ),
                SliverList.builder(
                  itemCount: s.largest.length,
                  itemBuilder: (context, i) {
                    final x = s.largest[i];
                    return ListTile(
                      key: Key('storage.thread.${x.id}'),
                      leading: Checkbox(
                        value: _picked.contains(x.id),
                        onChanged: _busy
                            ? null
                            : (v) => setState(
                                () => v == true
                                    ? _picked.add(x.id)
                                    : _picked.remove(x.id),
                              ),
                      ),
                      title: Text(
                        x.subject.isEmpty ? l.noSubject : x.subject,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                      subtitle: Text(
                        [
                          x.from,
                          formatFullDate(
                            x.date,
                            locale: Localizations.localeOf(context).toString(),
                          ),
                        ].join(' · '),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                      trailing: Text(
                        formatSize(x.bytes),
                        style: t.textTheme.labelLarge,
                      ),
                      onTap: () => Navigator.of(context).push(
                        MaterialPageRoute<void>(
                          builder: (_) =>
                              ThreadScreen(threadId: x.id, subject: x.subject),
                        ),
                      ),
                    );
                  },
                ),
                const SliverToBoxAdapter(child: SizedBox(height: 96)),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _AccountCard extends ConsumerStatefulWidget {
  const _AccountCard(this.use);
  final StorageUse use;

  @override
  ConsumerState<_AccountCard> createState() => _AccountCardState();
}

class _AccountCardState extends ConsumerState<_AccountCard> {
  static const _few = 4;
  bool _all = false;

  Folder? _folder(StorageUse f) =>
      Folder.values.where((x) => x.name == f.role).firstOrNull;

  void _open(StorageUse f) {
    final views = ref.read(selectedViewProvider.notifier);
    final known = _folder(f);
    views.select(
      known != null
          ? MailView.folder(known, accountId: widget.use.id)
          : MailView.mailbox(f.id, f.name, accountId: widget.use.id),
    );
    Navigator.of(context).popUntil((r) => r.isFirst);
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final cs = t.colorScheme;
    final use = widget.use;
    final account = ref.watch(accountByIdProvider)[use.id];
    // Asked of the provider: the page does not wait for it, and does without.
    final quota = ref.watch(quotaProvider(use.id)).value;
    final part = quota == null ? 0.0 : quota.used / quota.limit;
    final folders = _all ? use.folders : use.folders.take(_few).toList();
    return Card.outlined(
      clipBehavior: Clip.antiAlias,
      margin: const EdgeInsets.only(top: 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 12, 16, 8),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  account?.email ?? '',
                  style: t.textTheme.titleMedium,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
                const SizedBox(height: 4),
                if (quota != null) ...[
                  Text(
                    l.storageQuota(
                      formatSize(quota.used),
                      formatSize(quota.limit),
                    ),
                    style: TextStyle(color: part >= 0.9 ? cs.error : null),
                  ),
                  const SizedBox(height: 8),
                  LinearProgressIndicator(
                    value: part.clamp(0, 1),
                    color: part >= 0.9 ? cs.error : null,
                  ),
                  const SizedBox(height: 8),
                ],
                Text(
                  l.storageMail(use.messages, formatSize(use.bytes)),
                  style: t.textTheme.bodyMedium?.copyWith(
                    color: cs.onSurfaceVariant,
                  ),
                ),
              ],
            ),
          ),
          for (final f in folders)
            ListTile(
              key: Key('storage.folder.${f.id}'),
              dense: true,
              leading: Icon(switch (_folder(f)) {
                final x? => folderIcon(x),
                null => Icons.folder_outlined,
              }),
              title: Text(
                switch (_folder(f)) {
                  Folder.inbox => l.folderInbox,
                  final x? => folderLabel(l, x),
                  null => f.name,
                },
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
              trailing: Text(formatSize(f.bytes)),
              onTap: () => _open(f),
            ),
          if (use.folders.length > _few)
            TextButton(
              key: Key('storage.more.${use.id}'),
              onPressed: () => setState(() => _all = !_all),
              child: Text(_all ? l.showLess : l.showMore),
            ),
        ],
      ),
    );
  }
}
