import 'dart:math';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../mail/mail_controllers.dart';
import 'accounts_controller.dart';

final spamFilterStatusProvider = FutureProvider.autoDispose<SpamFilterStatus>(
  (ref) => ref.watch(apiProvider).spamFilter(),
);

/// Switch for the spam filter of an IMAP account. Nothing for the others:
/// Gmail and Outlook have their own, and without a Spam folder it has
/// nowhere to put mail.
class SpamFilterTile extends ConsumerStatefulWidget {
  const SpamFilterTile({super.key, required this.account});
  final Account account;

  @override
  ConsumerState<SpamFilterTile> createState() => _SpamFilterTileState();
}

class _SpamFilterTileState extends ConsumerState<SpamFilterTile> {
  bool _busy = false;

  Future<void> _set(bool on) async {
    final l = context.l10n;
    final toasts = context.toasts;
    final accounts = ref.read(accountsProvider.notifier);
    setState(() => _busy = true);
    try {
      await ref.read(apiProvider).setSpamFilter(widget.account.id, on);
      accounts.applySpamFilter(widget.account.id, on);
      if (mounted) ref.invalidate(spamFilterStatusProvider);
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final a = widget.account;
    if (a.provider != 'imap' && a.provider != 'pop3') {
      return const SizedBox.shrink();
    }
    final boxes = ref.watch(mailboxesProvider).value ?? const <Mailbox>[];
    if (!boxes.any((m) => m.accountId == a.id && m.role == 'spam')) {
      return const SizedBox.shrink();
    }
    final l = context.l10n;
    final s = a.spamFilter ? ref.watch(spamFilterStatusProvider).value : null;
    return SwitchListTile(
      key: Key('account.${a.id}.spamFilter'),
      contentPadding: EdgeInsets.zero,
      title: Text(l.spamFilter),
      subtitle: Text(
        s == null
            ? l.spamFilterHint
            : s.ready
            ? l.spamFilterReady(s.spam, s.other)
            : l.spamFilterLearning(
                min(s.spam, s.spamNeeded),
                s.spamNeeded,
                min(s.other, s.otherNeeded),
                s.otherNeeded,
              ),
      ),
      value: a.spamFilter,
      onChanged: _busy ? null : _set,
    );
  }
}
