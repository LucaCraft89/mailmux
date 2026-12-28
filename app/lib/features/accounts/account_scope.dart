import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/api/models.dart';
import '../auth/session_controller.dart';
import '../live/live_events.dart';
import '../mail/mail_view.dart';
import '../theme/theme_controller.dart';
import 'accounts_controller.dart';

/// The accounts the app shows, picked in the account switcher. Kept per
/// device, like the account a phone's mail app was last left on.
final accountScopeProvider =
    NotifierProvider<AccountScopeController, AccountScope>(
      AccountScopeController.new,
    );

class AccountScopeController extends Notifier<AccountScope> {
  static const _key = 'account_scope';

  @override
  AccountScope build() {
    final saved = AccountScope.decode(
      ref.watch(sharedPreferencesProvider).getString(_key),
    );
    // An account or group that no longer exists falls back to all of them.
    if (saved.accountId case final id?) {
      final accounts = ref.watch(accountsProvider);
      if (accounts.hasValue) {
        final a = accounts.value!.where((a) => a.id == id).firstOrNull;
        if (a == null) return AccountScope.all;
        if (saved.address case final x? when !a.isMe(x)) {
          return AccountScope.account(id);
        }
      }
    }
    if (saved.groupId case final id?) {
      final groups = ref.watch(accountGroupsProvider);
      if (groups.hasValue && !groups.value!.any((g) => g.id == id)) {
        return AccountScope.all;
      }
    }
    return saved;
  }

  void select(AccountScope scope) {
    if (scope == state) return;
    state = scope;
    unawaited(
      ref.read(sharedPreferencesProvider).setString(_key, scope.encode()),
    );
  }

  /// The next or previous entry of [choices], wrapping around: a swipe on the
  /// avatar walks through them.
  void step(List<AccountScope> choices, {int by = 1}) {
    if (choices.length < 2) return;
    var i = choices.indexOf(state);
    // An address is stepped from as its account is.
    if (i < 0) i = choices.indexWhere((c) => c.accountId == state.accountId);
    select(choices[((i < 0 ? 0 : i) + by) % choices.length]);
  }
}

/// Everything the switcher offers, in order: all accounts, each account,
/// then each group.
final scopeChoicesProvider = Provider<List<AccountScope>>((ref) {
  final accounts = ref.watch(accountsProvider).value ?? const <Account>[];
  final groups =
      ref.watch(accountGroupsProvider).value ?? const <AccountGroup>[];
  return [
    AccountScope.all,
    for (final a in accounts) AccountScope.account(a.id),
    for (final g in groups) AccountScope.group(g.id),
  ];
});

/// The account ids a scope covers (null: all of them).
Set<String>? scopeAccountIds(
  AccountScope scope,
  Map<String, AccountGroup> groups,
) {
  if (scope.accountId case final id?) return {id};
  if (scope.groupId case final id?) return {...?groups[id]?.members};
  return null;
}

/// Unread inbox conversations per account and group, refreshed on live
/// changes.
final unreadCountsProvider = FutureProvider<UnreadCounts>((ref) async {
  ref.watch(liveEventsProvider.select((s) => s.revision));
  if (ref.watch(sessionProvider.select((s) => s.phase)) !=
      SessionPhase.loggedIn) {
    return const UnreadCounts();
  }
  return ref.watch(apiProvider).unread();
});

extension UnreadOfScope on UnreadCounts {
  int of(AccountScope scope) => scope.address != null
      ? (addresses[scope.accountId] ?? const {})[scope.address] ?? 0
      : scope.accountId != null
      ? accounts[scope.accountId] ?? 0
      : scope.groupId != null
      ? groups[scope.groupId] ?? 0
      : total;
}
