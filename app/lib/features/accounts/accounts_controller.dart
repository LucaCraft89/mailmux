import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/api/models.dart';
import '../auth/session_controller.dart';

final accountsProvider =
    AsyncNotifierProvider<AccountsController, List<Account>>(
      AccountsController.new,
    );

class AccountsController extends AsyncNotifier<List<Account>> {
  @override
  Future<List<Account>> build() {
    final api = ref.watch(apiProvider);
    if (ref.watch(sessionProvider.select((s) => s.phase)) !=
        SessionPhase.loggedIn) {
      return Future.value(const []);
    }
    return api.accounts();
  }

  Future<void> refresh() async {
    final next = await AsyncValue.guard(() => ref.read(apiProvider).accounts());
    if (ref.mounted) state = next;
  }

  void applyStatus(String accountId, AccountStatus status) =>
      _patch(accountId, (a) => a.copyWith(status: status));

  void applyProgress(String accountId, ImportProgress p) => _patch(
    accountId,
    (a) => a.copyWith(
      importProgress: p,
      importDone: a.importDone || (p.total != null && p.done >= p.total!),
    ),
  );

  void _patch(String id, Account Function(Account) f) {
    final list = state.value;
    if (list == null) return;
    state = AsyncData([for (final a in list) a.id == id ? f(a) : a]);
  }
}

/// Lookup by id for colour dots and labels.
final accountByIdProvider = Provider<Map<String, Account>>((ref) {
  final list = ref.watch(accountsProvider).value ?? const [];
  return {for (final a in list) a.id: a};
});
