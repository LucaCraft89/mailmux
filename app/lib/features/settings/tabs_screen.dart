import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../mail/inbox_tabs.dart';
import '../mail/tabs.dart';
import '../../core/widgets/page_column.dart';
import '../../core/widgets/loading.dart';
import 'settings_pages.dart';

/// Own inbox tabs, and the senders whose mail always goes in one tab.
class TabsScreen extends ConsumerWidget {
  const TabsScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final data = ref.watch(tabsProvider).value;
    final muted = TextStyle(
      color: Theme.of(context).colorScheme.onSurfaceVariant,
    );

    Future<void> run(Future<void> Function() f) async {
      final toasts = context.toasts;
      try {
        await f();
        if (context.mounted) ref.invalidate(tabsProvider);
      } on ConflictException {
        toasts.error(l.tabNameTaken);
      } on ApiException catch (e) {
        toasts.error(describeError(l, e));
      }
    }

    Widget heading(String t) => Padding(
      padding: const EdgeInsets.fromLTRB(16, 24, 16, 4),
      child: Text(t, style: Theme.of(context).textTheme.titleMedium),
    );
    final api = ref.read(apiProvider);
    return Scaffold(
      appBar: AppBar(title: Text(l.inboxTabs)),
      body: data == null
          ? const Loading()
          : PageColumn(
              maxWidth: 720,
              child: ListView(
                children: [
                  heading(l.tabsOwn),
                  if (data.tabs.isEmpty)
                    Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 16),
                      child: Text(l.tabsOwnHint, style: muted),
                    ),
                  for (final t in data.tabs)
                    ListTile(
                      key: Key('tabs.${t.id}'),
                      leading: Icon(categoryIcon(t.id)),
                      title: Text(t.name),
                      onTap: () async {
                        final name = await askTabName(context, name: t.name);
                        if (name == null || name == t.name) return;
                        await run(() => api.renameTab(t.id, name));
                      },
                      trailing: IconButton(
                        key: Key('tabs.delete.${t.id}'),
                        tooltip: l.delete,
                        icon: const Icon(Icons.delete_outline),
                        onPressed: () async {
                          final yes = await showDialog<bool>(
                            context: context,
                            builder: (context) => AlertDialog(
                              title: Text(l.tabDeleteTitle(t.name)),
                              content: Text(l.tabDeleteBody),
                              actions: [
                                TextButton(
                                  onPressed: () => Navigator.pop(context),
                                  child: Text(l.cancel),
                                ),
                                FilledButton(
                                  key: const Key('tabs.delete.ok'),
                                  onPressed: () => Navigator.pop(context, true),
                                  child: Text(l.delete),
                                ),
                              ],
                            ),
                          );
                          if (yes == true) {
                            await run(() => api.deleteTab(t.id));
                          }
                        },
                      ),
                    ),
                  ListTile(
                    key: const Key('tabs.new'),
                    leading: const Icon(Icons.add),
                    title: Text(l.tabNew),
                    onTap: () => newTab(context, ref),
                  ),
                  if (data.quiet != null)
                    ListTile(
                      key: const Key('tabs.notices'),
                      leading: const Icon(Icons.notifications_outlined),
                      title: Text(l.noticePerTab),
                      onTap: () => Navigator.of(context).push(
                        MaterialPageRoute<void>(
                          builder: SettingsPage.notifications.open,
                        ),
                      ),
                    ),
                  heading(l.tabsSenders),
                  if (data.senders.isEmpty)
                    Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 16),
                      child: Text(l.tabsSendersHint, style: muted),
                    ),
                  for (final s in data.senders)
                    ListTile(
                      key: Key('tabs.sender.${s.address}'),
                      leading: Icon(categoryIcon(s.tab)),
                      title: Text(s.address),
                      subtitle: Text(tabName(l, s.tab, data.tabs)),
                      trailing: IconButton(
                        tooltip: l.remove,
                        icon: const Icon(Icons.close),
                        onPressed: () =>
                            run(() => api.setSenderTab(s.address, null)),
                      ),
                    ),
                  const SizedBox(height: 24),
                ],
              ),
            ),
    );
  }
}
