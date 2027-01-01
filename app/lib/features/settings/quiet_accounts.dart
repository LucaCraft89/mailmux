import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../core/widgets/loading.dart';
import '../../core/widgets/page_column.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../accounts/address_picker.dart';
import '../auth/session_controller.dart';

/// Accounts and single addresses whose mail does not notify. Null on servers
/// before 0.1.0-beta.9, whose rules cannot clean up later either.
final quietAccountsProvider = FutureProvider.autoDispose<Picked?>((ref) async {
  try {
    return await ref.watch(apiProvider).quietAccounts();
  } on NotFoundException {
    return null;
  }
});

/// The other way round: from those that are quiet to those that notify, and
/// back.
Picked allBut(Picked p, List<Account> accounts) {
  final whole = <String>{};
  final some = <GroupAddress>{};
  for (final a in accounts) {
    if (p.accounts.contains(a.id)) continue;
    final all = addressesOf(a).toSet();
    final rest = all.difference(p.addresses);
    rest.length == all.length ? whole.add(a.id) : some.addAll(rest);
  }
  return (accounts: whole, addresses: some);
}

/// Settings › Notifications › Accounts and addresses. Every change is saved
/// at once.
class QuietAccountsScreen extends ConsumerStatefulWidget {
  const QuietAccountsScreen({super.key});

  @override
  ConsumerState<QuietAccountsScreen> createState() =>
      _QuietAccountsScreenState();
}

class _QuietAccountsScreenState extends ConsumerState<QuietAccountsScreen> {
  /// What was tapped and is not saved yet.
  Picked? _quiet;
  Future<void> _saving = Future.value();

  void _set(Picked quiet) {
    setState(() => _quiet = quiet);
    // One after the other: the last tap is what stays.
    _saving = _saving.then((_) => _save(quiet));
  }

  Future<void> _save(Picked quiet) async {
    if (!mounted || _quiet != quiet) return;
    final l = context.l10n;
    final toasts = context.toasts;
    try {
      await ref.read(apiProvider).setQuietAccounts(quiet);
      if (!mounted) return;
      ref.invalidate(quietAccountsProvider);
      await ref.read(quietAccountsProvider.future);
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
    }
    if (mounted && _quiet == quiet) setState(() => _quiet = null);
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final accounts = ref.watch(accountsProvider).value ?? const <Account>[];
    final async = ref.watch(quietAccountsProvider);
    final quiet = _quiet ?? async.value;
    return Scaffold(
      appBar: AppBar(title: Text(l.noticeAccounts)),
      body: PageColumn(
        maxWidth: 640,
        child: quiet == null
            ? Center(
                child: async.hasError
                    ? Text(describeError(l, async.error!))
                    : const Loading(),
              )
            : ListView(
                padding: const EdgeInsets.all(16),
                children: [
                  Text(l.noticeAccountsIntro),
                  const SizedBox(height: 8),
                  AddressPicker(
                    name: 'notice',
                    picked: allBut(quiet, accounts),
                    onChanged: (p) => _set(allBut(p, accounts)),
                  ),
                ],
              ),
      ),
    );
  }
}
