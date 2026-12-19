import 'package:flutter/foundation.dart';

/// Mailbox roles understood by `GET /threads?role=`.
enum Folder { inbox, sent, drafts, archive, spam, trash }

/// What the list pane shows: a folder (optionally one account) or a search.
@immutable
class MailView {
  const MailView.folder(this.folder, {this.accountId})
    : query = null,
      groupId = null,
      mailboxId = null,
      mailboxName = null;
  const MailView.search(String this.query)
    : folder = null,
      accountId = null,
      groupId = null,
      mailboxId = null,
      mailboxName = null;

  /// The inbox of an account group: the accounts the user put together.
  const MailView.group(String this.groupId)
    : folder = Folder.inbox,
      accountId = null,
      query = null,
      mailboxId = null,
      mailboxName = null;

  /// One folder or label of one account (custom folders, Gmail labels).
  const MailView.mailbox(
    String this.mailboxId,
    String this.mailboxName, {
    required String this.accountId,
  }) : folder = null,
       groupId = null,
       query = null;

  static const unifiedInbox = MailView.folder(Folder.inbox);

  final Folder? folder;
  final String? accountId;
  final String? groupId;
  final String? query;
  final String? mailboxId;

  /// Display name only; not part of equality.
  final String? mailboxName;

  bool get isSearch => query != null;
  bool get isMailbox => mailboxId != null;

  @override
  bool operator ==(Object other) =>
      other is MailView &&
      other.folder == folder &&
      other.accountId == accountId &&
      other.groupId == groupId &&
      other.query == query &&
      other.mailboxId == mailboxId;

  @override
  int get hashCode => Object.hash(folder, accountId, groupId, query, mailboxId);

  @override
  String toString() =>
      'MailView($folder, $accountId, $groupId, $query, $mailboxId)';
}
