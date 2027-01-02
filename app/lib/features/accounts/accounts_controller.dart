import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/api/api_error.dart';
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

  /// Keeps what there is when the server does not answer.
  Future<void> lookAgain() async {
    try {
      final next = await ref.read(apiProvider).accounts();
      if (ref.mounted) state = AsyncData(next);
    } on ApiException {
      // The banner says that the server is away.
    }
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

  void applySpamFilter(String accountId, bool on) =>
      _patch(accountId, (a) => a.copyWith(spamFilter: on));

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

/// The user's account groups, in drawer order.
final accountGroupsProvider =
    AsyncNotifierProvider<AccountGroupsController, List<AccountGroup>>(
      AccountGroupsController.new,
    );

class AccountGroupsController extends AsyncNotifier<List<AccountGroup>> {
  @override
  Future<List<AccountGroup>> build() {
    final api = ref.watch(apiProvider);
    if (ref.watch(sessionProvider.select((s) => s.phase)) !=
        SessionPhase.loggedIn) {
      return Future.value(const []);
    }
    return api.accountGroups();
  }

  Future<AccountGroup> create(
    String name,
    List<String> accountIds,
    List<GroupAddress> addresses,
  ) async {
    final g = await ref
        .read(apiProvider)
        .createAccountGroup(name, accountIds, addresses);
    if (ref.mounted) state = AsyncData([...?state.value, g]);
    return g;
  }

  Future<void> save(AccountGroup g) async {
    final saved = await ref
        .read(apiProvider)
        .updateAccountGroup(g.id, g.name, g.accountIds, g.addresses);
    if (!ref.mounted) return;
    state = AsyncData([
      for (final x in state.value ?? const <AccountGroup>[])
        x.id == saved.id ? saved : x,
    ]);
  }

  Future<void> delete(String id) async {
    await ref.read(apiProvider).deleteAccountGroup(id);
    if (!ref.mounted) return;
    state = AsyncData([
      for (final x in state.value ?? const <AccountGroup>[])
        if (x.id != id) x,
    ]);
  }

  /// Moves a group in the drawer; shows the new order at once.
  Future<void> reorder(int from, int to) async {
    final list = [...?state.value];
    if (from < 0 || from >= list.length) return;
    final g = list.removeAt(from);
    list.insert(to.clamp(0, list.length), g);
    state = AsyncData(list);
    final saved = await ref.read(apiProvider).reorderAccountGroups([
      for (final x in list) x.id,
    ]);
    if (ref.mounted) state = AsyncData(saved);
  }
}

/// Lookup by id for view titles and the drafts filter.
final accountGroupByIdProvider = Provider<Map<String, AccountGroup>>((ref) {
  final list = ref.watch(accountGroupsProvider).value ?? const [];
  return {for (final g in list) g.id: g};
});
