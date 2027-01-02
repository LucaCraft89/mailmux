import 'package:flutter/foundation.dart';

/// Mailbox roles understood by `GET /threads?role=`.
///
/// [starred] and [snoozed] are not roles: they list threads from any folder
/// (`GET /threads?starred=true`, `?snoozed=true`).
enum Folder { inbox, starred, snoozed, sent, drafts, archive, spam, trash }

/// Which accounts the app shows: all of them, one, one address of it, or a
/// group the user made.
/// Picked in the account switcher; every folder and search follows it.
@immutable
class AccountScope {
  const AccountScope.account(String this.accountId)
    : address = null,
      groupId = null;
  const AccountScope.address(String this.accountId, String this.address)
    : groupId = null;
  const AccountScope.group(String this.groupId)
    : accountId = null,
      address = null;
  const AccountScope._all() : accountId = null, address = null, groupId = null;

  static const all = AccountScope._all();

  final String? accountId;

  /// Only the mail from or to this address of the account.
  final String? address;
  final String? groupId;

  bool get isAll => accountId == null && groupId == null;

  /// Stored form: `all`, `account:<id>`, `address:<id>:<address>` or
  /// `group:<id>`.
  String encode() => address != null
      ? 'address:$accountId:$address'
      : accountId != null
      ? 'account:$accountId'
      : groupId != null
      ? 'group:$groupId'
      : 'all';

  static AccountScope decode(String? s) {
    if (s == null) return all;
    if (s.startsWith('account:')) return AccountScope.account(s.substring(8));
    if (s.startsWith('address:')) {
      final at = s.indexOf(':', 8);
      if (at > 0) {
        return AccountScope.address(s.substring(8, at), s.substring(at + 1));
      }
    }
    if (s.startsWith('group:')) return AccountScope.group(s.substring(6));
    return all;
  }

  @override
  bool operator ==(Object other) =>
      other is AccountScope &&
      other.accountId == accountId &&
      other.address == address &&
      other.groupId == groupId;

  @override
  int get hashCode => Object.hash(accountId, address, groupId);

  @override
  String toString() => 'AccountScope(${encode()})';
}

/// What the list pane shows: a folder or a search, within an account scope.
@immutable
class MailView {
  const MailView.folder(
    this.folder, {
    this.accountId,
    this.address,
    this.groupId,
    this.category,
    this.unread = false,
    this.oldest = false,
  }) : query = null,
       byMeaning = false,
       mailboxId = null,
       mailboxName = null,
       labelId = null,
       labelName = null;
  const MailView.search(
    String this.query, {
    this.accountId,
    this.address,
    this.groupId,
    this.byMeaning = false,
  }) : folder = null,
       unread = false,
       oldest = false,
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
    this.address,
    this.groupId,
    this.unread = false,
    this.oldest = false,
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
    this.unread = false,
    this.oldest = false,
  }) : folder = null,
       address = null,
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
        address: scope.address,
        groupId: scope.groupId,
        byMeaning: byMeaning,
      );
    }
    if (isLabel) {
      return MailView.label(
        labelId!,
        labelName ?? '',
        accountId: scope.accountId,
        address: scope.address,
        groupId: scope.groupId,
        unread: unread,
        oldest: oldest,
      );
    }
    return MailView.folder(
      isMailbox ? Folder.inbox : folder!,
      accountId: scope.accountId,
      address: scope.address,
      groupId: scope.groupId,
      category: category,
      unread: unread,
      oldest: oldest,
    );
  }

  /// The inbox tab [category] (`primary`, `promotions`, ...) of this inbox.
  MailView withCategory(String? category) => MailView.folder(
    Folder.inbox,
    accountId: accountId,
    address: address,
    groupId: groupId,
    category: category,
    unread: unread,
    oldest: oldest,
  );

  /// The same place with only what is [unread], or with everything. A search
  /// has `is:unread` for it.
  MailView withUnread(bool unread) => _with(unread, oldest);

  /// The same place with the oldest first. A search is always newest first.
  MailView withOldest(bool oldest) => _with(unread, oldest);

  MailView _with(bool unread, bool oldest) => isSearch
      ? this
      : isLabel
      ? MailView.label(
          labelId!,
          labelName ?? '',
          accountId: accountId,
          address: address,
          groupId: groupId,
          unread: unread,
          oldest: oldest,
        )
      : isMailbox
      ? MailView.mailbox(
          mailboxId!,
          mailboxName ?? '',
          accountId: accountId!,
          unread: unread,
          oldest: oldest,
        )
      : MailView.folder(
          folder,
          accountId: accountId,
          address: address,
          groupId: groupId,
          category: category,
          unread: unread,
          oldest: oldest,
        );

  /// A search not limited to any account.
  bool get isUnscoped => accountId == null && groupId == null;

  static const unifiedInbox = MailView.folder(Folder.inbox);

  final Folder? folder;
  final String? accountId;

  /// One address of the account (see [AccountScope.address]).
  final String? address;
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

  /// Only conversations with something unread.
  final bool unread;

  /// Oldest first, to go through what has been waiting longest.
  final bool oldest;

  bool get isSearch => query != null;
  bool get isMailbox => mailboxId != null;
  bool get isLabel => labelId != null;

  @override
  bool operator ==(Object other) =>
      other is MailView &&
      other.folder == folder &&
      other.accountId == accountId &&
      other.address == address &&
      other.groupId == groupId &&
      other.query == query &&
      other.byMeaning == byMeaning &&
      other.mailboxId == mailboxId &&
      other.labelId == labelId &&
      other.category == category &&
      other.unread == unread &&
      other.oldest == oldest;

  @override
  int get hashCode => Object.hash(
    folder,
    accountId,
    address,
    groupId,
    query,
    byMeaning,
    mailboxId,
    labelId,
    category,
    unread,
    oldest,
  );

  @override
  String toString() =>
      'MailView($folder, $accountId, $address, $groupId, $query, $mailboxId, $labelId, $category, $unread, $oldest)';
}
