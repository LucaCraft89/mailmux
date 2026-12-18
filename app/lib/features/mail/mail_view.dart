import 'package:flutter/foundation.dart';

/// Mailbox roles understood by `GET /threads?role=`.
enum Folder { inbox, sent, drafts, archive, spam, trash }

/// What the list pane shows: a folder (optionally one account) or a search.
@immutable
class MailView {
  const MailView.folder(this.folder, {this.accountId}) : query = null;
  const MailView.search(String this.query) : folder = null, accountId = null;

  static const unifiedInbox = MailView.folder(Folder.inbox);

  final Folder? folder;
  final String? accountId;
  final String? query;

  bool get isSearch => query != null;

  @override
  bool operator ==(Object other) =>
      other is MailView &&
      other.folder == folder &&
      other.accountId == accountId &&
      other.query == query;

  @override
  int get hashCode => Object.hash(folder, accountId, query);

  @override
  String toString() => 'MailView($folder, $accountId, $query)';
}
