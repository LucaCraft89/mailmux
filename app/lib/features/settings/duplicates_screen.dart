import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/json.dart';
import '../../core/api/models.dart';
import '../../core/prefs/ui_prefs.dart';
import '../../core/toast/toast.dart';
import '../../core/widgets/sender_avatar.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import 'contacts_screen.dart';

final _foundProvider = FutureProvider.autoDispose<List<List<Contact>>>(
  (ref) => ref.watch(apiProvider).contactDuplicates(),
);

/// Synced: `contactsApart.<addresses>` is true for contacts the user said
/// are different people.
String _apartKey(List<Contact> l) =>
    ([for (final c in l) c.email]..sort()).join(' ');

/// Contacts that may be one person, without those told apart. An older
/// server finds none.
final contactDuplicatesProvider =
    Provider.autoDispose<AsyncValue<List<List<Contact>>>>((ref) {
      final apart = asJson(
        ref.watch(uiPrefsProvider.select((p) => p.at(['contactsApart']))),
      );
      return ref
          .watch(_foundProvider)
          .whenData(
            (all) => [
              for (final l in all)
                if (apart[_apartKey(l)] != true) l,
            ],
          );
    });

void refreshContacts(WidgetRef ref) {
  ref.invalidate(contactBookProvider);
  ref.invalidate(_foundProvider);
}

/// Contacts › Possible duplicates.
class DuplicatesScreen extends ConsumerWidget {
  const DuplicatesScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final list = ref.watch(contactDuplicatesProvider);
    return Scaffold(
      appBar: AppBar(title: Text(l.duplicatesTitle)),
      body: list.when(
        skipLoadingOnRefresh: true,
        loading: () => const Center(child: CircularProgressIndicator()),
        error: (e, _) => Center(child: Text(describeError(l, e))),
        data: (all) => all.isEmpty
            ? Center(child: Text(l.duplicatesNone))
            : Center(
                child: ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 640),
                  child: ListView.builder(
                    padding: const EdgeInsets.all(16),
                    itemCount: all.length + 1,
                    itemBuilder: (context, i) => i == 0
                        ? Padding(
                            padding: const EdgeInsets.only(bottom: 12),
                            child: Text(l.duplicatesHint),
                          )
                        : _DuplicateCard(
                            key: ValueKey(_apartKey(all[i - 1])),
                            contacts: all[i - 1],
                          ),
                  ),
                ),
              ),
      ),
    );
  }
}

class _DuplicateCard extends ConsumerStatefulWidget {
  const _DuplicateCard({super.key, required this.contacts});
  final List<Contact> contacts;

  @override
  ConsumerState<_DuplicateCard> createState() => _DuplicateCardState();
}

class _DuplicateCardState extends ConsumerState<_DuplicateCard> {
  late String _main = widget.contacts.first.email;
  bool _busy = false;

  Future<void> _merge() async {
    final l = context.l10n;
    final toasts = context.toasts;
    final main = widget.contacts.firstWhere((c) => c.email == _main);
    setState(() => _busy = true);
    try {
      await ref
          .read(apiProvider)
          .saveContact(
            main.email,
            main.name,
            others: {
              for (final c in widget.contacts) ...[
                if (c != main) c.email,
                ...c.others,
              ],
            }.toList(),
          );
      toasts.show(l.duplicatesMerged(main.name));
      if (mounted) refreshContacts(ref);
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final first = widget.contacts.first;
    return Card.outlined(
      margin: const EdgeInsets.only(bottom: 12),
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 8),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            RadioGroup<String>(
              groupValue: _main,
              onChanged: (v) => setState(() => _main = v ?? _main),
              child: Column(
                children: [
                  for (final c in widget.contacts)
                    RadioListTile<String>(
                      key: Key('duplicates.main.${c.email}'),
                      value: c.email,
                      secondary: SenderAvatar(address: c.email, name: c.name),
                      title: Text(c.name, overflow: TextOverflow.ellipsis),
                      subtitle: Text(
                        [
                          c.email,
                          if (c.sentCount > 0) l.contactSent(c.sentCount),
                          if (c.recvCount > 0) l.contactReceived(c.recvCount),
                        ].join(' · '),
                      ),
                    ),
                ],
              ),
            ),
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 4, 16, 0),
              child: Wrap(
                alignment: WrapAlignment.end,
                spacing: 8,
                children: [
                  TextButton(
                    key: Key('duplicates.apart.${first.email}'),
                    onPressed: _busy
                        ? null
                        : () => ref.read(uiPrefsProvider.notifier).set([
                            'contactsApart',
                            _apartKey(widget.contacts),
                          ], true),
                    child: Text(l.duplicatesApart),
                  ),
                  FilledButton.tonal(
                    key: Key('duplicates.merge.${first.email}'),
                    onPressed: _busy ? null : _merge,
                    child: Text(l.duplicatesMerge),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}
