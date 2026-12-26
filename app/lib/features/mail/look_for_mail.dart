import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../accounts/reconnect.dart';
import '../auth/session_controller.dart';
import 'mail_controllers.dart';
import 'mail_view.dart';

/// Whether somebody is waiting for the providers to answer.
final lookingForMailProvider = NotifierProvider<LookingForMail, bool>(
  LookingForMail.new,
);

class LookingForMail extends Notifier<bool> {
  @override
  bool build() => false;

  /// Has the server ask the providers of [accounts] (null: all) for new
  /// mail, and waits for what comes of it.
  Future<List<Looked>> look(List<String>? accounts) async {
    state = true;
    try {
      return await ref.read(apiProvider).lookForMail(accounts);
    } finally {
      if (ref.mounted) state = false;
    }
  }
}

/// Fetches the list of [view] again, and new mail for it from the providers.
/// Says something only where new mail is not simply there now.
Future<void> lookForMail(BuildContext context, WidgetRef ref, MailView view) =>
    _look(
      context,
      ref,
      accounts: view.accountId != null
          ? [view.accountId!]
          : view.groupId != null
          ? ref
                .read(accountGroupByIdProvider)[view.groupId]
                ?.accountIds
                .toList()
          : null,
      refresh: ref.read(threadListProvider(view).notifier).refresh,
      ask: !view.isSearch && !ref.read(lookingForMailProvider),
    );

/// "Sync now" of one account: also says when all is well.
Future<void> syncAccountNow(
  BuildContext context,
  WidgetRef ref,
  Account account,
) => _look(
  context,
  ref,
  accounts: [account.id],
  refresh: ref.read(accountsProvider.notifier).refresh,
  sayDone: true,
);

Future<void> _look(
  BuildContext context,
  WidgetRef ref, {
  required List<String>? accounts,
  required Future<void> Function() refresh,
  bool ask = true,
  bool sayDone = false,
}) async {
  if (!ask) return refresh();
  // What the server already has shows without waiting.
  final now = refresh();
  List<Looked> found;
  try {
    found = await ref.read(lookingForMailProvider.notifier).look(accounts);
  } on ApiException catch (e) {
    await now;
    // The list says itself that the server is away. An older server does
    // not know the question.
    if (sayDone && context.mounted) {
      context.toasts.error(describeError(context.l10n, e));
    }
    return;
  }
  await now;
  if (!context.mounted) return;
  await refresh();
  if (!context.mounted) return;
  _say(context, ref, found, sayDone: sayDone);
}

void _say(
  BuildContext context,
  WidgetRef ref,
  List<Looked> found, {
  required bool sayDone,
}) {
  const key = Key('look.result');
  final l = context.l10n;
  final byId = ref.read(accountByIdProvider);
  List<Account> those(LookState s) => [
    for (final f in found)
      if (f.state == s) ?byId[f.accountId],
  ];
  String names(List<Account> a) => a.map((x) => x.label).join(', ');

  final reauth = those(LookState.needsReauth);
  final failed = those(LookState.failed);
  final importing = those(LookState.importing);
  final busy = those(LookState.busy);
  if (reauth.isNotEmpty) {
    context.toasts.error(
      l.lookNeedsReauth(names(reauth)),
      key: key,
      action: ToastAction(l.reconnect, () {
        if (context.mounted) reconnectAccount(context, ref, reauth.first);
      }),
    );
  } else if (failed.isNotEmpty) {
    context.toasts.error(l.lookFailed(names(failed)), key: key);
  } else if (importing.isNotEmpty) {
    context.toasts.show(l.lookImporting(names(importing)), key: key);
  } else if (busy.isNotEmpty) {
    context.toasts.show(l.lookBusy(names(busy)), key: key);
  } else if (sayDone && found.any((f) => f.state == LookState.done)) {
    context.toasts.success(l.lookDone, key: key);
  } else if (sayDone) {
    context.toasts.show(l.lookOff, key: key);
  }
}
