import 'package:flutter/foundation.dart';

/// Mailbox roles understood by `GET /threads?role=`.
///
/// [snoozed] is not a role: it lists snoozed threads (`GET /threads?snoozed=true`).
enum Folder { inbox, snoozed, sent, drafts, archive, spam, trash }

/// Which accounts the app shows: all of them, one, or a group the user made.
/// Picked in the account switcher; every folder and search follows it.
@immutable
class AccountScope {
  const AccountScope.account(String this.accountId) : groupId = null;
  const AccountScope.group(String this.groupId) : accountId = null;
  const AccountScope._all() : accountId = null, groupId = null;

  static const all = AccountScope._all();

  final String? accountId;
  final String? groupId;

  bool get isAll => accountId == null && groupId == null;

  /// Stored form: `all`, `account:<id>` or `group:<id>`.
  String encode() => accountId != null
      ? 'account:$accountId'
      : groupId != null
      ? 'group:$groupId'
      : 'all';

  static AccountScope decode(String? s) {
    if (s == null) return all;
    if (s.startsWith('account:')) return AccountScope.account(s.substring(8));
    if (s.startsWith('group:')) return AccountScope.group(s.substring(6));
    return all;
  }

  @override
  bool operator ==(Object other) =>
      other is AccountScope &&
      other.accountId == accountId &&
      other.groupId == groupId;

  @override
  int get hashCode => Object.hash(accountId, groupId);

  @override
  String toString() => 'AccountScope(${encode()})';
}

/// What the list pane shows: a folder or a search, within an account scope.
@immutable
class MailView {
  const MailView.folder(
    this.folder, {
    this.accountId,
    this.groupId,
    this.category,
  }) : query = null,
       byMeaning = false,
       mailboxId = null,
       mailboxName = null,
       labelId = null,
       labelName = null;
  const MailView.search(
    String this.query, {
    this.accountId,
    this.groupId,
    this.byMeaning = false,
  }) : folder = null,
       mailboxId = null,
       mailboxName = null,
       labelId = null,
       labelName = null,
       category = null;

  /// Conversations with one Mailmux label, in any mailbox of the scope.
  const MailView.label(
    String this.labelId,
    String this.labelName, {
    this.accountId,
    this.groupId,
  }) : folder = null,
       query = null,
       byMeaning = false,
       mailboxId = null,
       mailboxName = null,
       category = null;

  /// One folder or label of one account (custom folders, Gmail labels).
  const MailView.mailbox(
    String this.mailboxId,
    String this.mailboxName, {
    required String this.accountId,
  }) : folder = null,
       groupId = null,
       query = null,
       byMeaning = false,
       labelId = null,
       labelName = null,
       category = null;

  /// The same place seen through [scope]. A folder or label of one account
  /// becomes the scope's inbox.
  MailView withScope(AccountScope scope) {
    if (isSearch) {
      return MailView.search(
        query!,
        accountId: scope.accountId,
        groupId: scope.groupId,
        byMeaning: byMeaning,
      );
    }
    if (isLabel) {
      return MailView.label(
        labelId!,
        labelName ?? '',
        accountId: scope.accountId,
        groupId: scope.groupId,
      );
    }
    return MailView.folder(
      isMailbox ? Folder.inbox : folder!,
      accountId: scope.accountId,
      groupId: scope.groupId,
      category: category,
    );
  }

  /// The inbox tab [category] (`primary`, `promotions`, ...) of this inbox.
  MailView withCategory(String? category) => MailView.folder(
    Folder.inbox,
    accountId: accountId,
    groupId: groupId,
    category: category,
  );

  /// A search not limited to any account.
  bool get isUnscoped => accountId == null && groupId == null;

  static const unifiedInbox = MailView.folder(Folder.inbox);

  final Folder? folder;
  final String? accountId;
  final String? groupId;
  final String? query;

  /// Search by what the words mean, best match first.
  final bool byMeaning;
  final String? mailboxId;

  /// Inbox tab (`GET /threads?category=`); null: the whole inbox, or the
  /// Primary tab when tabs are on.
  final String? category;

  /// Display name only; not part of equality.
  final String? mailboxName;

  /// A Mailmux label (`GET /threads?label=`).
  final String? labelId;

  /// Display name only; not part of equality.
  final String? labelName;

  bool get isSearch => query != null;
  bool get isMailbox => mailboxId != null;
  bool get isLabel => labelId != null;

  @override
  bool operator ==(Object other) =>
      other is MailView &&
      other.folder == folder &&
      other.accountId == accountId &&
      other.groupId == groupId &&
      other.query == query &&
      other.byMeaning == byMeaning &&
      other.mailboxId == mailboxId &&
      other.labelId == labelId &&
      other.category == category;

  @override
  int get hashCode => Object.hash(
    folder,
    accountId,
    groupId,
    query,
    byMeaning,
    mailboxId,
    labelId,
    category,
  );

  @override
  String toString() =>
      'MailView($folder, $accountId, $groupId, $query, $mailboxId, $labelId, $category)';
}
