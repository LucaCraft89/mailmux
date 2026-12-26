import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_client.dart';
import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../../core/widgets/page_column.dart';
import 'contacts_screen.dart' show contactBookProvider;
import 'dav_sign_in_dialog.dart';
import '../../core/widgets/loading.dart';

final cardDavProvider = FutureProvider.autoDispose<List<CardDavSource>>(
  (ref) => ref.watch(apiProvider).cardDavSources(),
);

/// Contacts › Sync from a server: the CardDAV address books Mailmux reads,
/// and writes to where the user wants that.
class CardDavScreen extends ConsumerStatefulWidget {
  const CardDavScreen({super.key});

  @override
  ConsumerState<CardDavScreen> createState() => _CardDavScreenState();
}

class _CardDavScreenState extends ConsumerState<CardDavScreen> {
  /// The source whose sync is running.
  String? _busy;

  void _reload() {
    ref.invalidate(cardDavProvider);
    ref.invalidate(contactBookProvider);
  }

  void _report(ToastController toasts, AppLocalizations l, CardDavSource s) {
    final e = s.error;
    if (e != null) {
      toasts.error(cardDavError(l, e) ?? l.errorUnexpected);
    } else if (s.syncedAt != null) {
      toasts.show(l.cardDavSynced(s.contacts));
    }
  }

  /// Adds an account, or signs in to [source] again.
  Future<void> _edit([CardDavSource? source]) async {
    final l = context.l10n;
    final toasts = context.toasts;
    final s = await showDialog<CardDavSource>(
      context: context,
      barrierDismissible: false,
      builder: (_) => DavSignInDialog<CardDavSource>(
        title: source == null ? l.cardDavAdd : l.cardDavSignIn,
        url: source?.url,
        username: source?.username,
        connect: (api, url, username, password) =>
            api.addCardDav(url, username, password),
      ),
    );
    if (s == null || !mounted) return;
    _reload();
    _report(toasts, l, s);
  }

  Future<void> _sync(CardDavSource s) =>
      _run(s, (api) => api.syncCardDav(s.id));

  Future<void> _run(
    CardDavSource s,
    Future<CardDavSource> Function(MailmuxApi api) ask,
  ) async {
    final l = context.l10n;
    final toasts = context.toasts;
    setState(() => _busy = s.id);
    try {
      _report(toasts, l, await ask(ref.read(apiProvider)));
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
    if (!mounted) return;
    setState(() => _busy = null);
    _reload();
  }

  Future<void> _remove(CardDavSource s) async {
    final l = context.l10n;
    final toasts = context.toasts;
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(l.cardDavRemoveTitle(s.host)),
        content: Text(l.cardDavRemoveBody),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(false),
            child: Text(l.cancel),
          ),
          FilledButton(
            key: const Key('carddav.remove.confirm'),
            onPressed: () => Navigator.of(context).pop(true),
            child: Text(l.remove),
          ),
        ],
      ),
    );
    if (ok != true || !mounted) return;
    try {
      await ref.read(apiProvider).removeCardDav(s.id);
      if (mounted) _reload();
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
  }

  Widget _tile(BuildContext context, CardDavSource s) {
    final l = context.l10n;
    final t = Theme.of(context);
    final error = s.error;
    final synced = s.syncedAt;
    final locale = Localizations.localeOf(context).toString();
    return ListTile(
      key: Key('carddav.row.${s.id}'),
      leading: Icon(
        error == null ? Icons.cloud_done_outlined : Icons.cloud_off_outlined,
        color: error == null ? null : t.colorScheme.error,
      ),
      title: Text(s.host, overflow: TextOverflow.ellipsis),
      subtitle: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(s.username, overflow: TextOverflow.ellipsis),
          if (error != null)
            Text(
              cardDavError(l, error) ?? l.errorUnexpected,
              style: TextStyle(color: t.colorScheme.error),
            )
          else
            Text(
              synced == null
                  ? l.cardDavFirstSync
                  : l.cardDavStatus(
                      s.contacts,
                      formatFullDate(synced, locale: locale),
                    ),
            ),
          if (error == 'carddav_auth')
            TextButton(
              key: Key('carddav.signin.${s.id}'),
              style: TextButton.styleFrom(padding: EdgeInsets.zero),
              onPressed: () => _edit(s),
              child: Text(l.cardDavSignIn),
            ),
        ],
      ),
      trailing: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          if (_busy == s.id)
            const Padding(
              padding: EdgeInsets.all(12),
              child: SizedBox.square(
                dimension: 24,
                child: CircularProgressIndicator(strokeWidth: 2),
              ),
            )
          else
            IconButton(
              key: Key('carddav.sync.${s.id}'),
              tooltip: l.syncNow,
              icon: const Icon(Icons.sync),
              onPressed: _busy == null ? () => _sync(s) : null,
            ),
          IconButton(
            key: Key('carddav.remove.${s.id}'),
            tooltip: l.remove,
            icon: const Icon(Icons.close),
            onPressed: () => _remove(s),
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    return Scaffold(
      appBar: AppBar(title: Text(l.cardDavTitle)),
      floatingActionButton: FloatingActionButton.extended(
        key: const Key('carddav.add'),
        onPressed: _edit,
        icon: const Icon(Icons.add),
        label: Text(l.cardDavAdd),
      ),
      body: PageColumn(
        maxWidth: 640,
        child: ref
            .watch(cardDavProvider)
            .when(
              loading: () => const Loading(),
              error: (e, _) => Center(child: Text(describeError(l, e))),
              data: (list) => ListView(
                padding: const EdgeInsets.only(bottom: 96),
                children: [
                  Padding(
                    padding: const EdgeInsets.all(16),
                    child: Text(l.cardDavIntro),
                  ),
                  for (final s in list) ...[
                    _tile(context, s),
                    SwitchListTile(
                      key: Key('carddav.write.${s.id}'),
                      contentPadding: const EdgeInsets.fromLTRB(56, 0, 24, 8),
                      title: Text(l.cardDavWriteBack),
                      subtitle: Text(l.cardDavWriteBackHint),
                      value: s.writeBack,
                      onChanged: _busy == null
                          ? (on) => _run(
                              s,
                              (api) => api.setCardDavWriteBack(s.id, on),
                            )
                          : null,
                    ),
                  ],
                ],
              ),
            ),
      ),
    );
  }
}
