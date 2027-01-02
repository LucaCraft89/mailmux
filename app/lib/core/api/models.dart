// Models mirroring docs/dev/api.md exactly. Field names follow the server's JSON.
import 'package:flutter/foundation.dart' show immutable, listEquals;

import 'json.dart';

enum UserRole { admin, user }

class Me {
  const Me({
    required this.id,
    required this.email,
    required this.displayName,
    required this.role,
    required this.totpEnabled,
    this.recoveryCodesLeft = 0,
    this.canTrackOpens = false,
  });

  final String id;
  final String email;
  final String displayName;
  final UserRole role;
  final bool totpEnabled;

  /// Unused two-factor recovery codes (0 when two-factor login is off).
  final int recoveryCodesLeft;

  /// The server can tell when sent mail is opened (others can reach it).
  final bool canTrackOpens;

  bool get isAdmin => role == UserRole.admin;

  factory Me.fromJson(Json j) => Me(
    id: jString(j, 'id'),
    email: jString(j, 'email'),
    displayName: jString(j, 'display_name'),
    role: jString(j, 'role') == 'admin' ? UserRole.admin : UserRole.user,
    totpEnabled: jBool(j, 'totp_enabled'),
    recoveryCodesLeft: (j['recovery_codes_left'] as num?)?.toInt() ?? 0,
    canTrackOpens: jBool(j, 'track_opens'),
  );

  Json toJson() => {
    'id': id,
    'email': email,
    'display_name': displayName,
    'role': role.name,
    'totp_enabled': totpEnabled,
    'recovery_codes_left': recoveryCodesLeft,
    'track_opens': canTrackOpens,
  };
}

class LoginResult {
  const LoginResult({
    required this.token,
    required this.expiresAt,
    required this.user,
  });
  final String token;
  final DateTime? expiresAt;
  final Me user;

  factory LoginResult.fromJson(Json j) => LoginResult(
    token: jString(j, 'token'),
    expiresAt: jDate(j, 'expires_at'),
    user: Me.fromJson(jMap(j, 'user')),
  );
}

class SessionInfo {
  const SessionInfo({
    required this.id,
    required this.deviceName,
    required this.createdAt,
    required this.lastSeen,
    required this.current,
  });
  final String id;
  final String deviceName;
  final DateTime? createdAt;
  final DateTime? lastSeen;
  final bool current;

  factory SessionInfo.fromJson(Json j) => SessionInfo(
    id: jString(j, 'id'),
    deviceName: jString(j, 'device_name'),
    createdAt: jDate(j, 'created_at'),
    lastSeen: jDate(j, 'last_seen'),
    current: jBool(j, 'current'),
  );
}

class TotpEnrollment {
  const TotpEnrollment({required this.secret, required this.otpauthUri});
  final String secret;
  final String otpauthUri;

  factory TotpEnrollment.fromJson(Json j) => TotpEnrollment(
    secret: jString(j, 'secret'),
    otpauthUri: jString(j, 'otpauth_uri'),
  );
}

enum AccountStatus { active, needsReauth, degraded, disabled, unknown }

AccountStatus parseAccountStatus(String s) => switch (s) {
  'active' => AccountStatus.active,
  'needs_reauth' => AccountStatus.needsReauth,
  'degraded' => AccountStatus.degraded,
  'disabled' => AccountStatus.disabled,
  _ => AccountStatus.unknown,
};

/// What came of looking for new mail in an account.
enum LookState { done, busy, importing, failed, needsReauth, off }

class Looked {
  const Looked(this.accountId, this.state);
  final String accountId;
  final LookState state;

  factory Looked.fromJson(Json j) =>
      Looked(jString(j, 'account_id'), switch (jString(j, 'state')) {
        'done' => LookState.done,
        'importing' => LookState.importing,
        'failed' => LookState.failed,
        'needs_reauth' => LookState.needsReauth,
        'off' => LookState.off,
        _ => LookState.busy,
      });
}

class ImportProgress {
  const ImportProgress({required this.done, this.total});
  final int done;
  final int? total;

  /// 0..1 when the total is known, otherwise null (indeterminate).
  double? get fraction {
    final t = total;
    if (t == null || t <= 0) return null;
    return (done / t).clamp(0.0, 1.0);
  }

  factory ImportProgress.fromJson(Json j) =>
      ImportProgress(done: jInt(j, 'done'), total: jIntOrNull(j, 'total'));
}

class Account {
  const Account({
    required this.id,
    required this.userId,
    required this.provider,
    required this.email,
    required this.displayName,
    required this.status,
    required this.statusDetail,
    required this.importDone,
    required this.importProgress,
    required this.lastSyncAt,
    required this.color,
    this.spamFilter = false,
    this.aliases = const [],
    this.aliasNames = const {},
    this.missingMessages = 0,
    this.missingFolders = const [],
  });

  /// How many messages, and which folders, the mail server lists but does not
  /// hand over.
  final int missingMessages;
  final List<String> missingFolders;

  /// Further addresses that reach this mailbox, lower case.
  final List<String> aliases;

  /// The names to send with from some of them, by address.
  final Map<String, String> aliasNames;

  /// Who a message sent from [address] (null: the main one) comes from.
  String nameOf(String? address) => aliasNames[address] ?? displayName;

  bool isMe(String address) {
    final a = address.trim().toLowerCase();
    return email.toLowerCase() == a || aliases.contains(a);
  }

  /// New mail goes through the filter that learns from reported spam.
  final bool spamFilter;

  final String id;
  final String userId;
  final String provider;
  final String email;
  final String displayName;
  final AccountStatus status;
  final String? statusDetail;
  final bool importDone;
  final ImportProgress importProgress;
  final DateTime? lastSyncAt;

  /// Server colour (e.g. `#3366ff`) or null; see [colorValue].
  final String? color;

  String get label => displayName.isNotEmpty ? displayName : email;

  /// ARGB colour for the account dot: the server value when it parses,
  /// otherwise a stable colour derived from the id.
  int get colorValue {
    final c = color;
    if (c != null) {
      final hex = c.replaceFirst('#', '');
      final v = int.tryParse(hex, radix: 16);
      if (v != null && hex.length == 6) return 0xFF000000 | v;
      if (v != null && hex.length == 8) return v;
    }
    return colorForId(id);
  }

  Account copyWith({
    AccountStatus? status,
    ImportProgress? importProgress,
    bool? importDone,
    bool? spamFilter,
    String? email,
  }) => Account(
    id: id,
    userId: userId,
    provider: provider,
    email: email ?? this.email,
    displayName: displayName,
    status: status ?? this.status,
    statusDetail: statusDetail,
    importDone: importDone ?? this.importDone,
    importProgress: importProgress ?? this.importProgress,
    lastSyncAt: lastSyncAt,
    color: color,
    spamFilter: spamFilter ?? this.spamFilter,
    aliases: aliases,
    aliasNames: aliasNames,
    missingMessages: missingMessages,
    missingFolders: missingFolders,
  );

  factory Account.fromJson(Json j) => Account(
    id: jString(j, 'id'),
    userId: jString(j, 'user_id'),
    provider: jString(j, 'provider', 'imap'),
    email: jString(j, 'email'),
    displayName: jString(j, 'display_name'),
    status: parseAccountStatus(jString(j, 'status')),
    statusDetail: jStringOrNull(j, 'status_detail'),
    importDone: jBool(j, 'import_done'),
    importProgress: ImportProgress.fromJson(jMap(j, 'import_progress')),
    lastSyncAt: jDate(j, 'last_sync_at'),
    color: jStringOrNull(j, 'color'),
    spamFilter: jBool(j, 'spam_filter'),
    aliases: jStringList(j, 'aliases'),
    aliasNames: {
      if (j['alias_names'] case final Map<String, dynamic> names)
        for (final e in names.entries)
          if (e.value case final String name) e.key: name,
    },
    missingMessages: jInt(jMap(j, 'missing'), 'messages'),
    missingFolders: jStringList(jMap(j, 'missing'), 'folders'),
  );
}

/// What the spam filter has to learn from (`GET /spam-filter`).
class SpamFilterStatus {
  const SpamFilterStatus({
    required this.spam,
    required this.other,
    required this.spamNeeded,
    required this.otherNeeded,
    required this.ready,
  });
  final int spam;
  final int other;
  final int spamNeeded;
  final int otherNeeded;
  final bool ready;

  factory SpamFilterStatus.fromJson(Json j) => SpamFilterStatus(
    spam: jInt(j, 'spam'),
    other: jInt(j, 'other'),
    spamNeeded: jInt(j, 'spam_needed'),
    otherNeeded: jInt(j, 'other_needed'),
    ready: jBool(j, 'ready'),
  );
}

const accountPalette = <int>[
  0xFF1E88E5, 0xFFE53935, 0xFF43A047, 0xFFFB8C00, 0xFF8E24AA, //
  0xFF00ACC1, 0xFFD81B60, 0xFF6D4C41, 0xFF3949AB, 0xFF7CB342,
];

int colorForId(String id) {
  var h = 0;
  for (final c in id.codeUnits) {
    h = (h * 31 + c) & 0x7fffffff;
  }
  return accountPalette[h % accountPalette.length];
}

enum Security { tls, starttls, plain }

class SmtpSettings {
  const SmtpSettings({
    required this.host,
    required this.port,
    required this.security,
    this.pinnedFingerprint,
  });
  final String host;
  final int port;
  final Security security;
  final String? pinnedFingerprint;

  SmtpSettings copyWith({String? pinnedFingerprint}) => SmtpSettings(
    host: host,
    port: port,
    security: security,
    pinnedFingerprint: pinnedFingerprint ?? this.pinnedFingerprint,
  );

  Json toJson() => {
    'host': host,
    'port': port,
    'security': security.name,
    if (pinnedFingerprint != null) 'pinned_fingerprint': pinnedFingerprint,
  };

  factory SmtpSettings.fromJson(Json j) => SmtpSettings(
    host: jString(j, 'host'),
    port: jInt(j, 'port', 465),
    security: parseSecurity(jString(j, 'security', 'tls')),
    pinnedFingerprint: jStringOrNull(j, 'pinned_fingerprint'),
  );
}

Security parseSecurity(String s) =>
    Security.values.firstWhere((v) => v.name == s, orElse: () => Security.tls);

/// `ImapConfig` from docs/dev/api.md. `GET /accounts/{id}/config` returns it
/// without the password (empty here).
class ImapConfig {
  const ImapConfig({
    required this.host,
    required this.port,
    required this.security,
    required this.username,
    required this.password,
    required this.smtp,
    this.pinnedFingerprint,
    this.pop3 = false,
    this.deleteAfterDays,
    this.excludeFolders = const [],
    this.smtpSavesSent = false,
  });
  final String host;
  final int port;
  final Security security;
  final String username;
  final String password;
  final SmtpSettings smtp;
  final String? pinnedFingerprint;

  /// A POP3 account (`Pop3Config`): same shape plus the fields below.
  final bool pop3;

  /// POP3: delete downloaded mail from the server after this many days;
  /// null leaves it there.
  final int? deleteAfterDays;

  /// IMAP: folders that are not synced (`*` stands for anything).
  final List<String> excludeFolders;

  /// IMAP: the sending server files the Sent copy itself.
  final bool smtpSavesSent;

  ImapConfig copyWith({String? pinnedFingerprint, SmtpSettings? smtp}) =>
      ImapConfig(
        host: host,
        port: port,
        security: security,
        username: username,
        password: password,
        smtp: smtp ?? this.smtp,
        pinnedFingerprint: pinnedFingerprint ?? this.pinnedFingerprint,
        pop3: pop3,
        deleteAfterDays: deleteAfterDays,
        excludeFolders: excludeFolders,
        smtpSavesSent: smtpSavesSent,
      );

  Json toJson() => {
    'host': host,
    'port': port,
    'security': security.name,
    'username': username,
    'auth': {'method': 'password', 'password': password},
    'smtp': smtp.toJson(),
    if (pinnedFingerprint != null) 'pinned_fingerprint': pinnedFingerprint,
    if (pop3) 'delete_after_days': deleteAfterDays,
    if (excludeFolders.isNotEmpty) 'exclude_folders': excludeFolders,
    if (smtpSavesSent) 'smtp_saves_sent': true,
  };

  factory ImapConfig.fromJson(Json j) => ImapConfig(
    host: jString(j, 'host'),
    port: jInt(j, 'port', 993),
    security: parseSecurity(jString(j, 'security', 'tls')),
    username: jString(j, 'username'),
    password: '',
    smtp: SmtpSettings.fromJson(
      j['smtp'] is Map<String, dynamic> ? j['smtp'] as Json : const {},
    ),
    pinnedFingerprint: jStringOrNull(j, 'pinned_fingerprint'),
    deleteAfterDays: j['delete_after_days'] is int
        ? j['delete_after_days'] as int
        : null,
  );
}

class Mailbox {
  const Mailbox({
    required this.id,
    required this.accountId,
    required this.remoteId,
    required this.name,
    required this.role,
    required this.selectable,
  });
  final String id;
  final String accountId;
  final String remoteId;
  final String name;
  final String role;
  final bool selectable;

  factory Mailbox.fromJson(Json j) => Mailbox(
    id: jString(j, 'id'),
    accountId: jString(j, 'account_id'),
    remoteId: jString(j, 'remote_id'),
    name: jString(j, 'name'),
    role: jString(j, 'role'),
    selectable: jBool(j, 'selectable', true),
  );
}

/// What a rule does to matching mail (`RuleAction` in docs/dev/api.md).
@immutable
class RuleAction {
  const RuleAction(
    this.type, {
    this.mailboxId,
    this.labelId,
    this.url,
    this.tab,
    this.then,
    this.days,
  });
  const RuleAction.toTab(String tab) : this('tab', tab: tab);

  /// [then] is `archive` or `trash`.
  const RuleAction.later(String then, int days)
    : this('later', then: then, days: days);
  static const archive = RuleAction('archive');
  static const markRead = RuleAction('mark_read');
  static const star = RuleAction('star');
  static const trash = RuleAction('trash');
  static const spam = RuleAction('spam');
  const RuleAction.label(String mailboxId)
    : this('label', mailboxId: mailboxId);
  const RuleAction.addLabel(String labelId)
    : this('add_label', labelId: labelId);
  const RuleAction.webhook(String url) : this('webhook', url: url);

  final String type;

  /// For `label`: the folder or label to put the mail in.
  final String? mailboxId;

  /// For `add_label`: the Mailmux label to put on.
  final String? labelId;

  /// For `tab`: a built-in inbox tab or the id of an own one.
  final String? tab;

  /// For `webhook`: the address to call.
  final String? url;

  /// For `later`: what happens, and how many days after the mail came.
  final String? then;
  final int? days;

  Json toJson() => {
    'type': type,
    'mailbox_id': ?mailboxId,
    'label_id': ?labelId,
    'url': ?url,
    'tab': ?tab,
    'then': ?then,
    'days': ?days,
  };

  factory RuleAction.fromJson(Json j) => RuleAction(
    jString(j, 'type'),
    mailboxId: jStringOrNull(j, 'mailbox_id'),
    labelId: jStringOrNull(j, 'label_id'),
    url: jStringOrNull(j, 'url'),
    tab: jStringOrNull(j, 'tab'),
    then: jStringOrNull(j, 'then'),
    days: (j['days'] as num?)?.toInt(),
  );

  @override
  bool operator ==(Object other) =>
      other is RuleAction &&
      other.tab == tab &&
      other.type == type &&
      other.mailboxId == mailboxId &&
      other.labelId == labelId &&
      other.url == url &&
      other.then == then &&
      other.days == days;

  @override
  int get hashCode =>
      Object.hash(type, mailboxId, labelId, url, tab, then, days);
}

/// A mail rule: a search query and what to do with new mail matching it.
@immutable
class MailRule {
  const MailRule({
    required this.id,
    required this.name,
    required this.enabled,
    required this.query,
    required this.actions,
    this.accountId,
    this.address,
    this.hits = 0,
    this.lastHitAt,
    this.webhookError,
  });
  final String id;
  final String name;
  final bool enabled;
  final String query;

  /// Only this account's mail; null for every account.
  final String? accountId;

  /// Only mail from or to this address of the account.
  final String? address;
  final List<RuleAction> actions;
  final int hits;
  final DateTime? lastHitAt;

  /// Why its last webhook call failed: a status, `blocked`, `unreachable`
  /// or `full`.
  final String? webhookError;

  /// The body of `POST /rules` and `PUT /rules/{id}`.
  static Json input({
    required String name,
    required bool enabled,
    required String query,
    required String? accountId,
    String? address,
    required List<RuleAction> actions,
  }) => {
    'name': name,
    'enabled': enabled,
    'query': query,
    'account_id': accountId,
    'address': address,
    'actions': [for (final a in actions) a.toJson()],
  };

  Json toInput({bool? enabled}) => input(
    name: name,
    enabled: enabled ?? this.enabled,
    query: query,
    accountId: accountId,
    address: address,
    actions: actions,
  );

  factory MailRule.fromJson(Json j) => MailRule(
    id: jString(j, 'id'),
    name: jString(j, 'name'),
    enabled: jBool(j, 'enabled', true),
    query: jString(j, 'query'),
    accountId: jStringOrNull(j, 'account_id'),
    address: jStringOrNull(j, 'address'),
    actions: [
      if (j['actions'] case final List<Object?> list)
        for (final a in list)
          if (a is Map<String, dynamic>) RuleAction.fromJson(a),
    ],
    hits: jInt(j, 'hits'),
    lastHitAt: jDate(j, 'last_hit_at'),
    webhookError: jStringOrNull(j, 'webhook_error'),
  );
}

/// One address of an account, in a group without the rest of the account.
typedef GroupAddress = ({String accountId, String address});

List<GroupAddress> groupAddresses(Object? list) => [
  for (final a in asJsonList(list))
    (accountId: jString(a, 'account_id'), address: jString(a, 'address')),
];

/// A user-defined set of accounts with its own inbox (`/account-groups`).
@immutable
class AccountGroup {
  const AccountGroup({
    required this.id,
    required this.name,
    this.accountIds = const [],
    this.addresses = const [],
  });
  final String id;
  final String name;

  /// Whole accounts.
  final List<String> accountIds;

  /// Single addresses of others.
  final List<GroupAddress> addresses;

  /// Every account with mail in the group.
  Set<String> get members => {
    ...accountIds,
    for (final a in addresses) a.accountId,
  };

  /// Whether what is written from [address] of [account] belongs in it.
  bool holds(Account account, String? address) {
    if (accountIds.contains(account.id)) return true;
    final from = (address ?? account.email).toLowerCase();
    return addresses.contains((accountId: account.id, address: from));
  }

  factory AccountGroup.fromJson(Json j) => AccountGroup(
    id: jString(j, 'id'),
    name: jString(j, 'name'),
    accountIds: jStringList(j, 'account_ids'),
    addresses: [
      for (final a in j['addresses'] as List? ?? const [])
        if (a is Json)
          (accountId: jString(a, 'account_id'), address: jString(a, 'address')),
    ],
  );

  @override
  bool operator ==(Object other) =>
      other is AccountGroup &&
      other.id == id &&
      other.name == name &&
      listEquals(other.accountIds, accountIds) &&
      listEquals(other.addresses, addresses);

  @override
  int get hashCode => Object.hash(
    id,
    name,
    Object.hashAll(accountIds),
    Object.hashAll(addresses),
  );
}

/// An address-book entry (`GET /contacts`, `GET /contacts/book`).
class Contact {
  const Contact({
    required this.email,
    this.name = '',
    this.sentCount = 0,
    this.recvCount = 0,
    this.saved = false,
    this.others = const [],
    this.members,
  });
  final String email;
  final String name;

  /// Set when this suggestion is a contact group: the addresses it stands
  /// for. [email] is then `group:<id>`.
  final List<String>? members;
  bool get isGroup => members != null;

  /// Messages the user wrote to it.
  final int sentCount;

  /// Messages received from it.
  final int recvCount;

  /// Added, edited or imported by the user, not only picked up from mail.
  final bool saved;

  /// Other addresses of the same person (address book only).
  final List<String> others;

  factory Contact.fromJson(Json j) => Contact(
    email: jString(j, 'email'),
    name: jString(j, 'name'),
    sentCount: jInt(j, 'sent_count'),
    recvCount: jInt(j, 'recv_count'),
    saved: jBool(j, 'saved'),
    others: [for (final o in (j['others'] as List? ?? const [])) '$o'],
  );

  /// What goes into a recipient chip: `Name <email>` when there is a name.
  String get recipient {
    if (name.isEmpty) return email;
    final n = name.replaceAll(RegExp(r'[<>"\r\n]'), '').trim();
    return n.isEmpty ? email : '$n <$email>';
  }
}

/// Address books on a server (`/carddav`).
@immutable
class CardDavSource {
  const CardDavSource({
    required this.id,
    required this.url,
    required this.username,
    this.error,
    this.syncedAt,
    this.contacts = 0,
    this.writeBack = false,
  });
  final String id;
  final String url;
  final String username;

  /// Changes made here are written to the server.
  final bool writeBack;

  /// Code of what went wrong last time (`carddav_auth`...), null if fine.
  final String? error;
  final DateTime? syncedAt;
  final int contacts;

  String get host => Uri.tryParse(url)?.host ?? url;

  factory CardDavSource.fromJson(Json j) => CardDavSource(
    id: jString(j, 'id'),
    url: jString(j, 'url'),
    username: jString(j, 'username'),
    error: j['error'] as String?,
    syncedAt: jDate(j, 'synced_at'),
    contacts: jInt(j, 'contacts'),
    writeBack: j['write_back'] == true,
  );
}

/// An AI assistant that may use the mail with its own key.
class Agent {
  const Agent({
    required this.id,
    required this.name,
    this.accountIds,
    this.addresses = const [],
    this.labelIds,
    this.canChange = false,
    this.lastUsed,
  });
  final String id;
  final String name;

  /// Null: every account.
  final List<String>? accountIds;

  /// Single addresses of further accounts.
  final List<GroupAddress> addresses;

  /// Only conversations with one of these labels; null: no such limit.
  final List<String>? labelIds;

  /// May also organise mail and write drafts.
  final bool canChange;
  final DateTime? lastUsed;

  factory Agent.fromJson(Json j) => Agent(
    id: jString(j, 'id'),
    name: jString(j, 'name'),
    accountIds: (j['account_ids'] as List?)?.whereType<String>().toList(),
    addresses: groupAddresses(j['addresses']),
    labelIds: (j['label_ids'] as List?)?.whereType<String>().toList(),
    canChange: j['can_change'] == true,
    lastUsed: jDate(j, 'last_used'),
  );
}

/// A new assistant with its key, which the server does not show again.
typedef NewAgent = ({Agent agent, String key});

/// An assistant asking for access. It chooses [name] itself; [to] is where
/// the access goes (null: a program on the user's own computer).
typedef AgentRequest = ({String name, String? to});

/// The reply sent on its own while the user is away.
class Away {
  const Away({
    required this.enabled,
    this.active = false,
    required this.starts,
    required this.ends,
    required this.subject,
    required this.text,
    required this.accounts,
    this.addresses = const [],
    this.knownOnly = false,
    this.answered = 0,
    this.answeredWho = const [],
  });

  final bool enabled;

  /// It answers mail right now.
  final bool active;
  final DateTime starts;

  /// The first moment it no longer answers.
  final DateTime ends;
  final String subject;
  final String text;

  /// Ids of the accounts whose mail is answered.
  final List<String> accounts;

  /// Single addresses of further accounts.
  final List<GroupAddress> addresses;

  /// Only people the user wrote to or has in the address book.
  final bool knownOnly;

  /// How many got it, and the latest of them.
  final int answered;
  final List<String> answeredWho;

  DateTime get lastDay {
    final t = ends.subtract(const Duration(seconds: 1));
    return DateTime(t.year, t.month, t.day);
  }

  factory Away.fromJson(Json j) => Away(
    enabled: jBool(j, 'enabled'),
    active: jBool(j, 'active'),
    starts: (jDate(j, 'starts') ?? DateTime(2000)).toLocal(),
    ends: (jDate(j, 'ends') ?? DateTime(2000)).toLocal(),
    subject: jString(j, 'subject'),
    text: jString(j, 'text'),
    accounts: jStringList(j, 'accounts'),
    addresses: groupAddresses(j['addresses']),
    knownOnly: jBool(j, 'known_only'),
    answered: jInt(j, 'answered'),
    answeredWho: jStringList(j, 'answered_who'),
  );
}

/// The calendar events are added to.
class CalendarTarget {
  const CalendarTarget({
    this.id = '',
    this.accounts = const [],
    this.addresses = const [],
    this.kind = 'caldav',
    this.auto = false,
    this.error,
    required this.url,
    required this.username,
    required this.calendars,
    required this.calendar,
  });

  /// Empty from servers that know only one.
  final String id;

  /// Mail accounts whose events go here rather than to the main one.
  final List<String> accounts;

  /// The same for single addresses, which win over their account.
  final List<GroupAddress> addresses;

  /// `caldav`, `google` or `microsoft`.
  final String kind;
  final String url;
  final String username;
  final List<({String url, String name})> calendars;

  /// The chosen one's address.
  final String calendar;

  /// Events in new mail are added without being asked.
  final bool auto;

  /// Why that last failed: an API error code.
  final String? error;

  /// Who one signs in with to use it, if not with a password.
  OAuthIdp? get idp => switch (kind) {
    'google' => OAuthIdp.google,
    'microsoft' => OAuthIdp.microsoft,
    _ => null,
  };

  String get host => switch (kind) {
    'google' => 'Google Calendar',
    'microsoft' => 'Outlook',
    _ => Uri.tryParse(url)?.host ?? url,
  };

  factory CalendarTarget.fromJson(Json j) => CalendarTarget(
    id: jString(j, 'id'),
    accounts: jStringList(j, 'accounts'),
    addresses: groupAddresses(j['addresses']),
    kind: jString(j, 'kind'),
    url: jString(j, 'url'),
    username: jString(j, 'username'),
    calendars: [
      for (final c in asJsonList(j['calendars']))
        (url: jString(c, 'url'), name: jString(c, 'name')),
    ],
    calendar: jString(j, 'calendar'),
    auto: jBool(j, 'auto'),
    error: jStringOrNull(j, 'error'),
  );
}

class ContactGroup {
  const ContactGroup({
    required this.id,
    required this.name,
    this.members = const [],
  });
  final String id;
  final String name;
  final List<String> members;

  factory ContactGroup.fromJson(Json j) => ContactGroup(
    id: jString(j, 'id'),
    name: jString(j, 'name'),
    members: jStringList(j, 'members'),
  );

  /// As a recipient suggestion.
  Contact get asSuggestion =>
      Contact(email: 'group:$id', name: name, members: members);

  /// Does what the user typed match the start of the name or of a word in it?
  bool matches(String q) {
    final n = name.toLowerCase();
    final t = q.trim().toLowerCase();
    if (t.isEmpty) return false;
    return n.startsWith(t) ||
        n.split(RegExp(r'\s+')).any((w) => w.startsWith(t));
  }

  @override
  bool operator ==(Object other) =>
      other is ContactGroup &&
      other.id == id &&
      other.name == name &&
      listEquals(other.members, members);

  @override
  int get hashCode => Object.hash(id, name, Object.hashAll(members));
}

/// Conversation actions of `POST /threads/actions`.
enum ThreadOp { archive, trash, spam, inbox, move, unlabel, destroy }

class SkippedAccount {
  const SkippedAccount({required this.accountId, required this.reason});
  final String accountId;
  final String reason;

  factory SkippedAccount.fromJson(Json j) => SkippedAccount(
    accountId: jString(j, 'account_id'),
    reason: jString(j, 'reason'),
  );
}

class ThreadActionResult {
  const ThreadActionResult({
    required this.changed,
    this.skipped = const [],
    this.more = false,
    this.queued = false,
    this.undo = const [],
  });

  /// The [parts] of one action done in several steps.
  factory ThreadActionResult.all(List<ThreadActionResult> parts) =>
      parts.length == 1
      ? parts.single
      : ThreadActionResult(
          changed: parts.fold(0, (n, p) => n + p.changed),
          queued: parts.any((p) => p.queued),
          skipped: {
            for (final p in parts)
              for (final s in p.skipped) (s.accountId, s.reason): s,
          }.values.toList(),
          undo: [for (final p in parts) ...p.undo],
        );
  final int changed;

  /// What puts the messages back where they were (`POST /threads/restore`).
  final List<Object?> undo;

  /// The server is away: it will be done when it is back.
  final bool queued;

  /// Emptying a folder: ask again for the rest.
  final bool more;
  final List<SkippedAccount> skipped;

  factory ThreadActionResult.fromJson(Json j) => ThreadActionResult(
    changed: jInt(j, 'changed'),
    more: jBool(j, 'more'),
    undo: j['undo'] as List? ?? const [],
    skipped: [
      for (final s in (j['skipped'] as List? ?? const []))
        if (s is Map<String, dynamic>) SkippedAccount.fromJson(s),
    ],
  );
}

/// The ids of all conversations in a list, loaded or not.
class AllThreads {
  const AllThreads({
    required this.ids,
    this.more = false,
    this.accountIds = const {},
  });
  final List<String> ids;

  /// There are others: these are the newest.
  final bool more;
  final Set<String> accountIds;

  factory AllThreads.fromJson(Json j) => AllThreads(
    ids: jStringList(j, 'ids'),
    more: jBool(j, 'more'),
    accountIds: jStringList(j, 'account_ids').toSet(),
  );
}

class ThreadSummary {
  const ThreadSummary({
    required this.id,
    required this.subject,
    required this.lastDate,
    required this.snippet,
    required this.participants,
    required this.messageCount,
    required this.unreadCount,
    required this.flagged,
    required this.hasAttachments,
    required this.accountIds,
    this.lastDateRaw,
    this.avatarAddr = '',
    this.avatarName = '',
    this.avatarVerified = false,
    this.own,
    this.snoozedUntil,
    this.muted = false,
    this.note,
    this.labels = const [],
    this.trust = 'normal',
    this.code,
    this.files = const [],
    this.fileCount = 0,
    this.opens,
    this.to = const [],
  });

  final String id;
  final String subject;

  /// Who it went to, when the user wrote all of it.
  final List<String> to;

  /// The one-time code in the latest message, for a day.
  final String? code;

  /// The first files of the conversation, and how many it has.
  final List<ThreadFile> files;
  final int fileCount;

  /// Whether the latest message sent with [SendRequest.trackOpens] was
  /// opened: `opened`, `auto` (only a program loaded it) or `no`.
  final String? opens;

  /// Ids of the Mailmux labels on any of its messages.
  final List<String> labels;
  final DateTime? lastDate;

  /// Hidden from the inbox until then (local time).
  final DateTime? snoozedUntil;

  /// New mail in it skips the inbox and does not notify.
  final bool muted;

  /// The start of the user's note on it.
  final String? note;

  /// `last_date` exactly as the server sent it. Used as the `before` paging
  /// cursor so no precision is lost (web DateTime has only milliseconds).
  final String? lastDateRaw;
  final String snippet;
  final List<String> participants;
  final int messageCount;
  final int unreadCount;
  final bool flagged;
  final bool hasAttachments;
  final List<String> accountIds;

  /// Whose picture the row shows: the latest sender who is not the user.
  final String avatarAddr;
  final String avatarName;

  /// The pictured message passed DMARC: brand logos may be shown.
  final bool avatarVerified;

  /// The user's address the pictured message is for or from.
  final GroupAddress? own;

  /// Worst trust badge among messages from others (`suspicious`,
  /// `caution`, `normal`, `trusted`).
  final String trust;

  /// Suspicious or caution: the row warns, and no brand logo is shown.
  bool get risky => trust == 'suspicious' || trust == 'caution';

  bool get unread => unreadCount > 0;

  ThreadSummary copyWith({
    bool? flagged,
    int? unreadCount,
    List<String>? labels,
  }) => ThreadSummary(
    id: id,
    subject: subject,
    lastDate: lastDate,
    snippet: snippet,
    participants: participants,
    messageCount: messageCount,
    unreadCount: unreadCount ?? this.unreadCount,
    flagged: flagged ?? this.flagged,
    hasAttachments: hasAttachments,
    accountIds: accountIds,
    lastDateRaw: lastDateRaw,
    avatarAddr: avatarAddr,
    avatarName: avatarName,
    avatarVerified: avatarVerified,
    own: own,
    snoozedUntil: snoozedUntil,
    muted: muted,
    note: note,
    labels: labels ?? this.labels,
    trust: trust,
    code: code,
    files: files,
    fileCount: fileCount,
    opens: opens,
    to: to,
  );

  factory ThreadSummary.fromJson(Json j) => ThreadSummary(
    id: jString(j, 'id'),
    subject: jString(j, 'subject'),
    lastDate: jDate(j, 'last_date'),
    snippet: jString(j, 'snippet'),
    participants: jStringList(j, 'participants'),
    messageCount: jInt(j, 'message_count', 1),
    unreadCount: jInt(j, 'unread_count'),
    flagged: jBool(j, 'flagged'),
    hasAttachments: jBool(j, 'has_attachments'),
    accountIds: jStringList(j, 'account_ids'),
    lastDateRaw: jStringOrNull(j, 'last_date'),
    avatarAddr: jString(j, 'avatar_addr'),
    avatarName: jString(j, 'avatar_name'),
    avatarVerified: jBool(j, 'avatar_verified'),
    own: switch (j['own']) {
      final Json o => (
        accountId: jString(o, 'account_id'),
        address: jString(o, 'address'),
      ),
      _ => null,
    },
    snoozedUntil: jDate(j, 'snoozed_until'),
    muted: jBool(j, 'muted'),
    note: jStringOrNull(j, 'note'),
    labels: jStringList(j, 'labels'),
    trust: jString(j, 'trust', 'normal'),
    code: jStringOrNull(j, 'code'),
    files: asJsonList(j['files']).map(ThreadFile.fromJson).toList(),
    fileCount: jInt(j, 'file_count'),
    opens: jStringOrNull(j, 'opens'),
    to: jStringList(j, 'to'),
  );
}

/// What is known about the opening of a message the user sent.
@immutable
class SentOpens {
  const SentOpens({
    this.openedAt,
    this.lastOpenedAt,
    this.openedBy,
    this.count = 0,
    this.autoAt,
    this.autoBy,
  });
  final DateTime? openedAt;
  final DateTime? lastOpenedAt;

  /// `gmail`, `yahoo` or `other`.
  final String? openedBy;
  final int count;

  /// A program loaded it on its own: `apple`, `gmail` or `scanner`.
  final DateTime? autoAt;
  final String? autoBy;

  /// As in [ThreadSummary.opens].
  String get state => openedAt != null
      ? 'opened'
      : autoAt != null
      ? 'auto'
      : 'no';

  static SentOpens? fromJson(Object? j) => j is! Json
      ? null
      : SentOpens(
          openedAt: jDate(j, 'opened_at'),
          lastOpenedAt: jDate(j, 'last_opened_at'),
          openedBy: jStringOrNull(j, 'opened_by'),
          count: jInt(j, 'opens'),
          autoAt: jDate(j, 'auto_at'),
          autoBy: jStringOrNull(j, 'auto_by'),
        );
}

/// A file that a row of the mail list names.
@immutable
class ThreadFile {
  const ThreadFile({
    required this.messageId,
    required this.kind,
    required this.info,
  });
  final String messageId;

  /// See [AttachedFile.kind].
  final String kind;
  final AttachmentInfo info;

  factory ThreadFile.fromJson(Json j) => ThreadFile(
    messageId: jString(j, 'message_id'),
    kind: jString(j, 'kind', 'other'),
    info: AttachmentInfo.fromJson(j),
  );
}

/// A Mailmux label: kept on the server, usable on mail of any account.
@immutable
/// A blocked or allowed sender (`SenderEntry` in docs/dev/api.md).
@immutable
class SenderEntry {
  const SenderEntry(this.pattern, this.kind);

  /// A lowercase address, or `@domain` for a whole domain.
  final String pattern;

  /// `block` or `allow`.
  final String kind;

  bool get blocked => kind == 'block';

  factory SenderEntry.fromJson(Json j) =>
      SenderEntry(jString(j, 'pattern'), jString(j, 'kind', 'block'));
}

class MailLabel {
  const MailLabel({required this.id, required this.name, this.color});
  final String id;
  final String name;

  /// A palette name (`teal`, ...) or `#rrggbb`; null: the default colour.
  final String? color;

  factory MailLabel.fromJson(Json j) => MailLabel(
    id: jString(j, 'id'),
    name: jString(j, 'name'),
    color: jStringOrNull(j, 'color'),
  );

  @override
  bool operator ==(Object other) =>
      other is MailLabel &&
      other.id == id &&
      other.name == name &&
      other.color == color;

  @override
  int get hashCode => Object.hash(id, name, color);
}

/// An own tab of the inbox.
@immutable
class MailTab {
  const MailTab({required this.id, required this.name});
  final String id;
  final String name;

  factory MailTab.fromJson(Json j) =>
      MailTab(id: jString(j, 'id'), name: jString(j, 'name'));

  @override
  bool operator ==(Object other) =>
      other is MailTab && other.id == id && other.name == name;

  @override
  int get hashCode => Object.hash(id, name);
}

/// Own tabs, and senders whose mail always goes in one tab (a built-in word
/// or the id of an own one).
class MailTabs {
  const MailTabs({this.tabs = const [], this.senders = const [], this.quiet});
  final List<MailTab> tabs;
  final List<({String address, String tab})> senders;

  /// Tabs whose mail does not notify. Null on servers before 0.1.0-beta.8,
  /// which have no rules for single addresses nor `from:=` either.
  final Set<String>? quiet;
}

class MessageRow {
  const MessageRow({
    required this.id,
    required this.accountId,
    required this.threadId,
    required this.messageIdHdr,
    required this.subject,
    required this.fromAddr,
    required this.fromName,
    required this.toAddrs,
    required this.ccAddrs,
    required this.date,
    required this.snippet,
    required this.hasAttachments,
    required this.attachmentNames,
    required this.isSeen,
    required this.isFlagged,
    required this.isAnswered,
    required this.isDraft,
    required this.mailboxes,
    this.threadMuted = false,
    this.threadNote,
  });

  final String id;
  final String accountId;
  final String? threadId;
  final String? messageIdHdr;
  final String subject;
  final String fromAddr;
  final String fromName;
  final List<String> toAddrs;
  final List<String> ccAddrs;
  final DateTime? date;
  final String snippet;
  final bool hasAttachments;
  final List<String> attachmentNames;
  final bool isSeen;
  final bool isFlagged;
  final bool isAnswered;
  final bool isDraft;

  /// `role:name` strings, e.g. `inbox:INBOX`.
  final List<String> mailboxes;

  /// Its conversation is muted (only from `GET /threads/{id}`).
  final bool threadMuted;

  /// The user's note on its conversation, empty without one. Null from
  /// servers that have no notes.
  final String? threadNote;

  String get fromLabel => fromName.isNotEmpty ? fromName : fromAddr;

  MessageRow copyWith({bool? isSeen, bool? isFlagged}) => MessageRow(
    id: id,
    accountId: accountId,
    threadId: threadId,
    messageIdHdr: messageIdHdr,
    subject: subject,
    fromAddr: fromAddr,
    fromName: fromName,
    toAddrs: toAddrs,
    ccAddrs: ccAddrs,
    date: date,
    snippet: snippet,
    hasAttachments: hasAttachments,
    attachmentNames: attachmentNames,
    isSeen: isSeen ?? this.isSeen,
    isFlagged: isFlagged ?? this.isFlagged,
    isAnswered: isAnswered,
    isDraft: isDraft,
    mailboxes: mailboxes,
    threadMuted: threadMuted,
    threadNote: threadNote,
  );

  factory MessageRow.fromJson(Json j) => MessageRow(
    id: jString(j, 'id'),
    accountId: jString(j, 'account_id'),
    threadId: jStringOrNull(j, 'thread_id'),
    messageIdHdr: jStringOrNull(j, 'message_id_hdr'),
    subject: jString(j, 'subject'),
    fromAddr: jString(j, 'from_addr'),
    fromName: jString(j, 'from_name'),
    toAddrs: jStringList(j, 'to_addrs'),
    ccAddrs: jStringList(j, 'cc_addrs'),
    date: jDate(j, 'date'),
    snippet: jString(j, 'snippet'),
    hasAttachments: jBool(j, 'has_attachments'),
    attachmentNames: jStringList(j, 'attachment_names'),
    isSeen: jBool(j, 'is_seen'),
    isFlagged: jBool(j, 'is_flagged'),
    isAnswered: jBool(j, 'is_answered'),
    isDraft: jBool(j, 'is_draft'),
    mailboxes: jStringList(j, 'mailboxes'),
    threadMuted: jBool(j, 'thread_muted'),
    threadNote: jStringOrNull(j, 'thread_note'),
  );
}

/// A started passkey login or registration.
class PasskeyChallenge {
  const PasskeyChallenge(this.id, this.options);
  final String id;

  /// WebAuthn options for the browser, binary fields in base64url.
  final Json options;

  factory PasskeyChallenge.fromJson(Json j) =>
      PasskeyChallenge(jString(j, 'id'), j['options'] as Json? ?? const {});
}

/// A sign-in at the identity provider under way.
class SsoStart {
  const SsoStart({required this.url, required this.key});
  final String url;
  final String key;

  factory SsoStart.fromJson(Json j) =>
      SsoStart(url: jString(j, 'url'), key: jString(j, 'key'));
}

/// The identity provider and the user's account there.
class SsoStatus {
  const SsoStatus({this.name, this.account, this.lastUsedAt});
  final String? name;

  /// Null when none is linked.
  final String? account;
  final DateTime? lastUsedAt;

  factory SsoStatus.fromJson(Json j) {
    final link = j['link'] as Json?;
    return SsoStatus(
      name: jStringOrNull(j, 'name'),
      account: link == null ? null : jString(link, 'name'),
      lastUsedAt: link == null
          ? null
          : DateTime.tryParse(jString(link, 'last_used_at')),
    );
  }
}

/// The server's language model. [model] is empty when there is none.
class AiStatus {
  const AiStatus({
    required this.model,
    this.host = '',
    this.own = false,
    this.writing,
  });
  final String model;
  final String host;

  /// It runs in the server's own network, so mail does not leave it.
  final bool own;

  /// The one for drafts and the assistant, when it is another.
  final AiStatus? writing;

  factory AiStatus.fromJson(Json j) => AiStatus(
    model: jString(j, 'model'),
    host: jString(j, 'host'),
    own: jBool(j, 'own'),
    writing: switch (j['writing']) {
      final Json w => AiStatus.fromJson(w),
      _ => null,
    },
  );
}

/// The overview of new mail: the last one, and what is under way.
class DigestState {
  const DigestState({
    this.nextAt,
    this.making = false,
    this.error = '',
    this.madeAt,
    this.seen = true,
    this.digest,
  });

  /// The next daily one; null when only made on request.
  final DateTime? nextAt;
  final bool making;
  final String error;
  final DateTime? madeAt;
  final bool seen;
  final Digest? digest;

  factory DigestState.fromJson(Json j) => DigestState(
    nextAt: DateTime.tryParse(jString(j, 'next_at')),
    making: jBool(j, 'making'),
    error: jString(j, 'error'),
    madeAt: DateTime.tryParse(jString(j, 'made_at')),
    seen: jBool(j, 'seen'),
    digest: j['digest'] is Json ? Digest.fromJson(j['digest'] as Json) : null,
  );
}

class Digest {
  const Digest({
    required this.days,
    required this.lines,
    required this.rest,
    required this.more,
    required this.other,
    required this.model,
    required this.host,
    required this.own,
  });
  final int days;
  final List<({String text, List<DigestSource> about})> lines;

  /// New conversations no line is about.
  final List<DigestSource> rest;
  final int more;

  /// How many are in the other tabs of the inbox.
  final Map<String, int> other;

  /// Empty when there was nothing to write.
  final String model;
  final String host;
  final bool own;

  factory Digest.fromJson(Json j) {
    List<Json> list(Object? l) => (l as List? ?? const []).cast<Json>();
    List<DigestSource> sources(Object? l) => [
      for (final s in list(l)) DigestSource.fromJson(s),
    ];
    return Digest(
      days: jInt(j, 'days'),
      lines: [
        for (final x in list(j['lines']))
          (text: jString(x, 'text'), about: sources(x['about'])),
      ],
      rest: sources(j['rest']),
      more: jInt(j, 'more'),
      other: {
        for (final e in (j['other'] as Json? ?? const {}).entries)
          e.key: e.value as int,
      },
      model: jString(j, 'model'),
      host: jString(j, 'host'),
      own: jBool(j, 'own'),
    );
  }
}

class DigestSource {
  const DigestSource({
    required this.threadId,
    required this.subject,
    required this.from,
    this.suspicious = false,
  });
  final String threadId;
  final String subject;
  final String from;

  /// It looks dangerous, so the model did not get it.
  final bool suspicious;

  factory DigestSource.fromJson(Json j) => DigestSource(
    threadId: jString(j, 'thread_id'),
    subject: jString(j, 'subject'),
    from: jString(j, 'from'),
    suspicious: jBool(j, 'suspicious'),
  );
}

/// A message an answer may be from, by its number in the answer.
class AskSource {
  const AskSource({required this.n, required this.mail, this.date});
  final int n;
  final DigestSource mail;
  final DateTime? date;

  factory AskSource.fromJson(Json j) => AskSource(
    n: jInt(j, 'n'),
    mail: DigestSource.fromJson(j),
    date: DateTime.tryParse(jString(j, 'date')),
  );
}

/// Mail kept from language models and assistants outside the server.
class AiPrivate {
  const AiPrivate({
    this.accountIds = const [],
    this.labelIds = const [],
    this.people = const [],
  });
  final List<String> accountIds;
  final List<String> labelIds;

  /// Addresses, or `@domain`.
  final List<String> people;

  factory AiPrivate.fromJson(Json j) {
    List<String> l(String k) =>
        (j[k] as List?)?.whereType<String>().toList() ?? const [];
    return AiPrivate(
      accountIds: l('account_ids'),
      labelIds: l('label_ids'),
      people: l('people'),
    );
  }

  Json toJson() => {
    'account_ids': accountIds,
    'label_ids': labelIds,
    'people': people,
  };

  AiPrivate copyWith({
    List<String>? accountIds,
    List<String>? labelIds,
    List<String>? people,
  }) => AiPrivate(
    accountIds: accountIds ?? this.accountIds,
    labelIds: labelIds ?? this.labelIds,
    people: people ?? this.people,
  );
}

/// What the assistant looked up: a search, or a message it read.
class ChatLookup {
  const ChatLookup({this.query = '', this.mail});
  final String query;
  final DigestSource? mail;

  factory ChatLookup.fromJson(Json j) => ChatLookup(
    query: jString(j, 'query'),
    mail: j['mail'] is Json ? DigestSource.fromJson(j['mail'] as Json) : null,
  );
}

/// What the assistant would do; only the user can.
sealed class Proposal {
  const Proposal();

  static Proposal? fromJson(Json j) => switch (jString(j, 'kind')) {
    'change' => ChangeProposal(
      action: jString(j, 'action'),
      label: jString(j, 'label'),
      mail: [
        for (final m in j['mail'] as List<dynamic>? ?? const [])
          (
            mail: DigestSource.fromJson(m as Json),
            date: DateTime.tryParse(jString(m, 'date')),
          ),
      ],
    ),
    'draft' => DraftProposal(
      accountId: jString(j, 'account_id'),
      to: [for (final a in j['to'] as List<dynamic>? ?? const []) '$a'],
      cc: [for (final a in j['cc'] as List<dynamic>? ?? const []) '$a'],
      subject: jString(j, 'subject'),
      text: jString(j, 'text'),
      inReplyToMessage: j['in_reply_to_message'] as String?,
    ),
    _ => null,
  };
}

class ChangeProposal extends Proposal {
  const ChangeProposal({
    required this.action,
    required this.mail,
    this.label = '',
  });
  final String action;
  final String label;
  final List<({DigestSource mail, DateTime? date})> mail;

  /// What takes it back, where that is exact.
  String? get undo => switch (action) {
    'archive' || 'delete' => 'inbox',
    'inbox' => 'archive',
    'star' => 'unstar',
    'add_label' => 'remove_label',
    'remove_label' => 'add_label',
    _ => null,
  };
}

class DraftProposal extends Proposal {
  const DraftProposal({
    required this.accountId,
    required this.to,
    required this.cc,
    required this.subject,
    required this.text,
    this.inReplyToMessage,
  });
  final String accountId;
  final List<String> to;
  final List<String> cc;
  final String subject;
  final String text;
  final String? inReplyToMessage;
}

/// Mail an assistant asks to move to Trash.
class TrashRequest {
  const TrashRequest({
    required this.id,
    required this.askedBy,
    required this.messages,
  });
  final String id;
  final String askedBy;

  /// Newest first.
  final List<MessageRow> messages;

  factory TrashRequest.fromJson(Json j) => TrashRequest(
    id: jString(j, 'id'),
    askedBy: jString(j, 'asked_by'),
    messages: asJsonList(j['messages']).map(MessageRow.fromJson).toList(),
  );
}

class AiAdminConfig {
  const AiAdminConfig({
    required this.configured,
    required this.url,
    required this.model,
    required this.hasKey,
    this.writing,
  });
  final bool configured;
  final String url;
  final String model;
  final bool hasKey;

  /// The one for writing; null on a server that knows only one.
  final AiAdminConfig? writing;

  factory AiAdminConfig.fromJson(Json j) => AiAdminConfig(
    configured: jBool(j, 'configured'),
    url: jString(j, 'url'),
    model: jString(j, 'model'),
    hasKey: jBool(j, 'has_key'),
    writing: switch (j['writing']) {
      final Json w => AiAdminConfig.fromJson(w),
      _ => null,
    },
  );
}

class SsoAdminConfig {
  const SsoAdminConfig({
    required this.configured,
    required this.name,
    required this.issuer,
    required this.clientId,
    required this.redirectUri,
  });
  final bool configured;
  final String name;
  final String issuer;
  final String clientId;
  final String redirectUri;

  factory SsoAdminConfig.fromJson(Json j) => SsoAdminConfig(
    configured: jBool(j, 'configured'),
    name: jString(j, 'name'),
    issuer: jString(j, 'issuer'),
    clientId: jString(j, 'client_id'),
    redirectUri: jString(j, 'redirect_uri'),
  );
}

class PasskeyInfo {
  const PasskeyInfo({
    required this.id,
    required this.name,
    this.createdAt,
    this.lastUsedAt,
  });
  final String id;
  final String name;
  final DateTime? createdAt;
  final DateTime? lastUsedAt;

  factory PasskeyInfo.fromJson(Json j) => PasskeyInfo(
    id: jString(j, 'id'),
    name: jString(j, 'name'),
    createdAt: DateTime.tryParse(jString(j, 'created_at')),
    lastUsedAt: DateTime.tryParse(jString(j, 'last_used_at')),
  );
}

class AttachmentInfo {
  const AttachmentInfo({
    required this.filename,
    required this.contentType,
    required this.size,
    required this.contentId,
    required this.isInline,
    required this.partIndex,
    this.inBody = false,
  });

  /// The formatted text shows this picture already.
  final bool inBody;
  final String? filename;
  final String contentType;
  final int size;
  final String? contentId;
  final bool isInline;
  final int partIndex;

  factory AttachmentInfo.fromJson(Json j) => AttachmentInfo(
    filename: jStringOrNull(j, 'filename'),
    contentType: jString(j, 'content_type', 'application/octet-stream'),
    size: jInt(j, 'size'),
    contentId: jStringOrNull(j, 'content_id'),
    isInline: jBool(j, 'is_inline'),
    partIndex: jInt(j, 'part_index'),
    inBody: jBool(j, 'in_body'),
  );
}

class ListUnsubscribe {
  const ListUnsubscribe({required this.uris, required this.oneClick});
  final List<String> uris;
  final bool oneClick;

  factory ListUnsubscribe.fromJson(Json j) => ListUnsubscribe(
    uris: jStringList(j, 'uris'),
    oneClick: jBool(j, 'one_click'),
  );
}

/// A line of the user's own log (`GET /activity`).
class ActivityEntry {
  const ActivityEntry({
    required this.id,
    required this.action,
    this.at,
    this.agent,
    this.account,
    this.detail = const {},
    this.ip,
  });
  final int id;

  /// Such as `login.success`.
  final String action;
  final DateTime? at;

  /// The assistant that did it or that it is about.
  final String? agent;

  /// Address of the mail account it is about.
  final String? account;
  final Json detail;
  final String? ip;

  factory ActivityEntry.fromJson(Json j) => ActivityEntry(
    id: jInt(j, 'id'),
    action: jString(j, 'action'),
    at: jDate(j, 'at'),
    agent: j['agent'] as String?,
    account: j['account'] as String?,
    detail: j['detail'] is Json ? j['detail'] as Json : const {},
    ip: j['ip'] as String?,
  );
}

/// When notifications wait.
class QuietHours {
  const QuietHours({
    this.on = false,
    this.starts = 22 * 60,
    this.ends = 7 * 60,
    this.weekends = false,
    this.utcOffset = 0,
  });
  final bool on;

  /// Minutes after midnight; over midnight if [ends] is the smaller one.
  final int starts;
  final int ends;

  /// All of Saturday and Sunday too.
  final bool weekends;

  /// Minutes ahead of UTC.
  final int utcOffset;

  QuietHours copyWith({
    bool? on,
    int? starts,
    int? ends,
    bool? weekends,
    int? utcOffset,
  }) => QuietHours(
    on: on ?? this.on,
    starts: starts ?? this.starts,
    ends: ends ?? this.ends,
    weekends: weekends ?? this.weekends,
    utcOffset: utcOffset ?? this.utcOffset,
  );

  factory QuietHours.fromJson(Json j) => QuietHours(
    on: jBool(j, 'on'),
    starts: jInt(j, 'starts'),
    ends: jInt(j, 'ends'),
    weekends: jBool(j, 'weekends'),
    utcOffset: jInt(j, 'utc_offset'),
  );

  Json toJson() => {
    'on': on,
    'starts': starts,
    'ends': ends,
    'weekends': weekends,
    'utc_offset': utcOffset,
  };
}

/// How much mail an account or folder holds.
class StorageUse {
  const StorageUse({
    required this.id,
    this.role = '',
    this.name = '',
    required this.messages,
    required this.bytes,
    this.folders = const [],
  });

  /// Of the account or the folder.
  final String id;
  final String role;
  final String name;
  final int messages;
  final int bytes;

  /// The largest first.
  final List<StorageUse> folders;

  factory StorageUse.fromJson(Json j) => StorageUse(
    id: jString(j, j.containsKey('mailbox_id') ? 'mailbox_id' : 'account_id'),
    role: jString(j, 'role'),
    name: jString(j, 'name'),
    messages: jInt(j, 'messages'),
    bytes: jInt(j, 'bytes'),
    folders: [
      for (final f in j['folders'] as List? ?? const <Object>[])
        StorageUse.fromJson(f as Json),
    ],
  );
}

/// One of the largest conversations.
typedef ReadBy = ({String reader, DateTime? at});

/// One file attached to a message, in the list of all files.
class AttachedFile {
  const AttachedFile({
    required this.messageId,
    required this.threadId,
    required this.accountId,
    required this.subject,
    required this.from,
    required this.date,
    required this.n,
    required this.kind,
    required this.info,
  });
  final String messageId;
  final String? threadId;
  final String accountId;
  final String subject;
  final String from;

  /// As the server wrote it: the cursor must not lose its microseconds.
  final String date;

  /// Its place in the message.
  final int n;

  /// `image`, `pdf`, `document`, `sheet`, `slides`, `archive`, `media`, `other`.
  final String kind;
  final AttachmentInfo info;

  DateTime? get day => DateTime.tryParse(date)?.toLocal();

  factory AttachedFile.fromJson(Json j) => AttachedFile(
    messageId: jString(j, 'message_id'),
    threadId: jStringOrNull(j, 'thread_id'),
    accountId: jString(j, 'account_id'),
    subject: jString(j, 'subject'),
    from: jString(j, 'from'),
    date: jString(j, 'date'),
    n: jInt(j, 'n'),
    kind: jString(j, 'kind', 'other'),
    info: AttachmentInfo.fromJson(j),
  );
}

class LargeThread {
  const LargeThread({
    required this.id,
    required this.subject,
    required this.from,
    required this.messages,
    required this.bytes,
    this.date,
  });
  final String id;
  final String subject;

  /// Who sent its largest message.
  final String from;
  final int messages;
  final int bytes;
  final DateTime? date;

  factory LargeThread.fromJson(Json j) => LargeThread(
    id: jString(j, 'thread_id'),
    subject: jString(j, 'subject'),
    from: jString(j, 'from'),
    messages: jInt(j, 'messages'),
    bytes: jInt(j, 'bytes'),
    date: jDate(j, 'date'),
  );
}

/// A sender one can unsubscribe from (`GET /newsletters`).
class Newsletter {
  const Newsletter({
    required this.accountId,
    required this.address,
    required this.name,
    required this.messages,
    required this.read,
    required this.messageId,
    this.lastDate,
    this.way,
    this.unsubscribedAt,
    this.accepted = false,
  });
  final String accountId;
  final String address;
  final String name;

  /// In the last days, and how many of them were read.
  final int messages;
  final int read;

  /// The latest message.
  final String messageId;
  final DateTime? lastDate;
  final ListUnsubscribe? way;
  final DateTime? unsubscribedAt;

  /// The sender took the request to stop.
  final bool accepted;

  String get label => name.isNotEmpty ? name : address;

  /// Goes on although it was asked to stop, after a few days to do so.
  bool get stillWrites {
    final at = unsubscribedAt;
    final last = lastDate;
    return at != null &&
        last != null &&
        last.isAfter(at.add(const Duration(days: 3)));
  }

  factory Newsletter.fromJson(Json j) => Newsletter(
    accountId: jString(j, 'account_id'),
    address: jString(j, 'address'),
    name: jString(j, 'name'),
    messages: jInt(j, 'messages'),
    read: jInt(j, 'read'),
    messageId: jString(j, 'message_id'),
    lastDate: jDate(j, 'last_date'),
    way: switch (j['list_unsubscribe']) {
      final Json u => ListUnsubscribe.fromJson(u),
      _ => null,
    },
    unsubscribedAt: jDate(j, 'unsubscribed_at'),
    accepted: jBool(j, 'accepted'),
  );
}

/// The event a message is about (`Invite` in docs/dev/api.md).
class Invite {
  const Invite({
    required this.method,
    this.title,
    this.location,
    this.join,
    this.start,
    this.end,
    this.allDay = false,
    this.timeZone,
    this.repeats,
    this.organizer,
    this.attendees = const [],
    this.more = 0,
    this.answer,
    this.answerFrom,
    this.occurrence = false,
    this.replaced,
  });

  /// `request`, `cancel`, `reply`, `counter` or `publish`.
  final String method;
  final String? title;
  final String? location;

  /// The video call, at a service the server knows.
  final Uri? join;

  /// In the reader's time zone, or as written when the event names none
  /// that is known.
  final DateTime? start;

  /// The last day, included, when [allDay].
  final DateTime? end;
  final bool allDay;

  /// The event's name for a time zone the server does not know.
  final String? timeZone;
  final String? repeats;
  final InvitePerson? organizer;
  final List<InvitePerson> attendees;
  final int more;

  /// What the user answered: `accepted`, `tentative` or `declined`.
  final String? answer;

  /// The user's address an answer would come from; null when there is
  /// nothing to answer.
  final String? answerFrom;

  /// It is about one date of a series, and the others stay as they are.
  final bool occurrence;

  /// A later mail changed the event, or called it off.
  final ({DateTime? date, bool cancelled})? replaced;

  /// Well past, and not to come again.
  bool over(DateTime now) =>
      repeats == null &&
      !allDay &&
      switch (end ?? start) {
        final t? => now.isAfter(t.add(const Duration(hours: 2))),
        _ => false,
      };

  factory Invite.fromJson(Json j) {
    // Times without an offset parse as local ones: shown as written.
    DateTime? time(String key) =>
        DateTime.tryParse(jStringOrNull(j, key) ?? '')?.toLocal();
    final organizer = j['organizer'];
    return Invite(
      method: jString(j, 'method', 'publish'),
      title: jStringOrNull(j, 'title'),
      location: jStringOrNull(j, 'location'),
      join: switch (Uri.tryParse(jStringOrNull(j, 'join') ?? '')) {
        final u? when u.isScheme('https') && u.host.isNotEmpty => u,
        _ => null,
      },
      start: time('start'),
      end: time('end'),
      allDay: jBool(j, 'all_day'),
      timeZone: jStringOrNull(j, 'time_zone'),
      repeats: jStringOrNull(j, 'repeats'),
      organizer: organizer is Map<String, dynamic>
          ? InvitePerson.fromJson(organizer)
          : null,
      attendees: asJsonList(j['attendees']).map(InvitePerson.fromJson).toList(),
      more: jInt(j, 'more'),
      answer: jStringOrNull(j, 'answer'),
      answerFrom: jStringOrNull(j, 'answer_from'),
      occurrence: jBool(j, 'occurrence'),
      replaced: switch (j['replaced']) {
        final Map<String, dynamic> r => (
          date: DateTime.tryParse(jStringOrNull(r, 'date') ?? '')?.toLocal(),
          cancelled: jBool(r, 'cancelled'),
        ),
        _ => null,
      },
    );
  }
}

/// A ticket or reservation in a message (`Booking` in docs/dev/api.md).
class Booking {
  const Booking({
    required this.kind,
    required this.title,
    required this.start,
    this.end,
    this.allDay = false,
    this.location,
    this.reference,
    this.cancelled = false,
  });
  final String kind;
  final String title;

  /// As the clocks show it there.
  final DateTime? start;

  /// The last day, included, when [allDay].
  final DateTime? end;
  final bool allDay;
  final String? location;
  final String? reference;
  final bool cancelled;

  /// A time with an offset is in the time of its place: shown as it is.
  /// One in UTC says nothing about the place: shown in the reader's.
  static DateTime? _time(String? s) => s == null
      ? null
      : DateTime.tryParse(s.replaceFirst(RegExp(r'[+-]\d\d:\d\d$'), ''))
            ?.toLocal();

  factory Booking.fromJson(Json j) => Booking(
    kind: jString(j, 'kind', 'event'),
    title: jString(j, 'title'),
    start: _time(jStringOrNull(j, 'start')),
    end: _time(jStringOrNull(j, 'end')),
    allDay: jBool(j, 'all_day'),
    location: jStringOrNull(j, 'location'),
    reference: jStringOrNull(j, 'reference'),
    cancelled: jBool(j, 'cancelled'),
  );
}

/// A parcel a message tells about.
class Parcel {
  const Parcel({
    required this.carrier,
    required this.number,
    required this.url,
  });
  final String carrier;
  final String number;

  /// On the carrier's own site.
  final Uri url;

  /// Null for a link that is none.
  static Parcel? fromJson(Json j) {
    final url = Uri.tryParse(jString(j, 'url'));
    return url == null || url.scheme != 'https'
        ? null
        : Parcel(
            carrier: jString(j, 'carrier'),
            number: jString(j, 'number'),
            url: url,
          );
  }
}

/// A meeting the text of a message talks about. What it leaves open is null.
class Plan {
  const Plan({
    required this.text,
    this.title,
    this.date,
    this.time,
    this.end,
    this.place,
  });

  /// The sentence that says so.
  final String text;
  final String? title;
  final DateTime? date;

  /// Times of day, since midnight.
  final Duration? time;
  final Duration? end;
  final String? place;

  static Duration? _clock(String? s) {
    final p = s?.split(':').map(int.tryParse).toList();
    if (p == null || p.length < 2 || p[0] == null || p[1] == null) return null;
    return Duration(hours: p[0]!, minutes: p[1]!);
  }

  factory Plan.fromJson(Json j) => Plan(
    text: jString(j, 'text'),
    title: jStringOrNull(j, 'title'),
    date: DateTime.tryParse(jStringOrNull(j, 'date') ?? ''),
    time: _clock(jStringOrNull(j, 'time')),
    end: _clock(jStringOrNull(j, 'end')),
    place: jStringOrNull(j, 'place'),
  );
}

class InvitePerson {
  const InvitePerson(this.name, this.address, this.status);
  final String? name;
  final String address;

  /// `accepted`, `declined`, `tentative` or `none`.
  final String status;

  String get label => name ?? address;

  factory InvitePerson.fromJson(Json j) => InvitePerson(
    jStringOrNull(j, 'name'),
    jString(j, 'address'),
    jString(j, 'status', 'none'),
  );
}

class MessageBody {
  const MessageBody({
    required this.row,
    required this.text,
    required this.html,
    required this.attachments,
    required this.listUnsubscribe,
    required this.hasCalendar,
    required this.remoteContentBlocked,
    this.trust,
    this.details,
    this.signature,
    this.encryption,
    this.invite,
    this.bookings = const [],
    this.parcels = const [],
    this.autoCalendar,
    this.spamFiltered = false,
    this.plans = const [],
    this.virusScan = false,
    this.receiptTo,
    this.readBy = const [],
    this.opens,
    this.code,
    this.certified,
    this.bounce,
  });

  /// A mail server says that it could not deliver a message.
  final Bounce? bounce;

  /// Italian certified mail or a receipt of it.
  final CertifiedMail? certified;

  /// A one-time code to copy; only for a day.
  final String? code;

  final MessageRow row;
  final String text;

  /// Sanitised server-side; still rendered only in a sandbox.
  final String? html;
  final List<AttachmentInfo> attachments;
  final ListUnsubscribe? listUnsubscribe;
  final bool hasCalendar;
  final bool remoteContentBlocked;

  /// Null from a server without trust scores.
  final Trust? trust;

  /// Null from a server before 0.1.0-beta.2.
  final MailDetails? details;

  /// Null for mail that is not signed or encrypted.
  final MessageSignature? signature;

  /// Null for mail not encrypted with OpenPGP, and from a server before
  /// 0.1.0-beta.9.
  final MailEncryption? encryption;
  final Invite? invite;
  final List<Booking> bookings;
  final List<Parcel> parcels;
  final List<Plan> plans;

  /// The calendar the message's events went to on their own.
  final String? autoCalendar;

  /// The account's own spam filter moved it to Spam.
  final bool spamFiltered;

  /// The server can check the attachments for viruses.
  final bool virusScan;

  /// Asked for a read receipt and has no answer yet.
  final String? receiptTo;

  /// Who confirmed to have read this message of the user.
  final List<ReadBy> readBy;

  /// Whether it was opened; null when it was sent without asking for that.
  final SentOpens? opens;

  factory MessageBody.fromJson(Json j) {
    final lu = j['list_unsubscribe'];
    final html = jStringOrNull(j, 'html');
    return MessageBody(
      row: MessageRow.fromJson(j),
      text: jString(j, 'text'),
      html: (html == null || html.trim().isEmpty) ? null : html,
      attachments: asJsonList(j['attachments'])
          .map(AttachmentInfo.fromJson)
          .toList(),
      listUnsubscribe: lu is Map<String, dynamic>
          ? ListUnsubscribe.fromJson(lu)
          : null,
      hasCalendar: jBool(j, 'has_calendar'),
      code: jStringOrNull(j, 'code'),
      remoteContentBlocked: jBool(j, 'remote_content_blocked'),
      trust: j['trust'] is Map<String, dynamic>
          ? Trust.fromJson(j['trust'] as Json)
          : null,
      details: j['details'] is Map<String, dynamic>
          ? MailDetails.fromJson(j['details'] as Json)
          : null,
      signature: j['signature'] is Map<String, dynamic>
          ? MessageSignature.fromJson(j['signature'] as Json)
          : null,
      encryption: j['encryption'] is Map<String, dynamic>
          ? MailEncryption.fromJson(j['encryption'] as Json)
          : null,
      bounce: switch (j['bounce']) {
        final Map<String, dynamic> b => Bounce.fromJson(b),
        _ => null,
      },
      certified: j['certified'] is Map<String, dynamic>
          ? CertifiedMail.fromJson(j['certified'] as Json)
          : null,
      autoCalendar: jStringOrNull(j, 'auto_calendar'),
      spamFiltered: jBool(j, 'spam_filtered'),
      virusScan: jBool(j, 'virus_scan'),
      receiptTo: jStringOrNull(j, 'receipt_to'),
      readBy: [
        if (j['read_by'] case final List<dynamic> l)
          for (final r in l)
            if (r is Map<String, dynamic>)
              (reader: jString(r, 'reader'), at: jDate(r, 'read_at')),
      ],
      opens: SentOpens.fromJson(j['opens']),
      plans: asJsonList(j['plans']).map(Plan.fromJson).toList(),
      bookings: asJsonList(j['bookings']).map(Booking.fromJson).toList(),
      parcels: asJsonList(j['parcels']).map(Parcel.fromJson).nonNulls.toList(),
      invite: j['invite'] is Map<String, dynamic>
          ? Invite.fromJson(j['invite'] as Json)
          : null,
    );
  }
}

/// What makes a message Italian certified mail (`Certified` in
/// docs/dev/api.md).
/// What a mail server could not deliver (`Bounce` in docs/dev/api.md).
class Bounce {
  const Bounce({required this.recipients, this.message});
  final List<Undelivered> recipients;

  /// The message it is about, when the user sent it and it is here.
  final String? message;

  factory Bounce.fromJson(Json j) => Bounce(
    recipients: asJsonList(j['recipients']).map(Undelivered.fromJson).toList(),
    message: jStringOrNull(j, 'message'),
  );
}

class Undelivered {
  const Undelivered({
    required this.address,
    required this.delayed,
    required this.reason,
    this.detail,
  });
  final String address;

  /// The server still tries.
  final bool delayed;
  final String reason;

  /// The other server's own words.
  final String? detail;

  factory Undelivered.fromJson(Json j) => Undelivered(
    address: jString(j, 'address'),
    delayed: jBool(j, 'delayed'),
    reason: jString(j, 'reason'),
    detail: jStringOrNull(j, 'detail'),
  );
}

class CertifiedMail {
  const CertifiedMail({
    required this.kind,
    this.part,
    this.note = '',
    this.verified = false,
    this.attachments = const [],
  });

  /// `message`, `ordinary`, or what a receipt says.
  final String kind;

  /// The part with the message in the envelope.
  final int? part;

  /// What the provider wrote around it.
  final String note;

  /// The provider's signature was checked.
  final bool verified;

  /// The files of the message in the envelope.
  final List<AttachmentInfo> attachments;

  /// The text shown is the one in the envelope.
  bool get hasInside => kind == 'message' && part != null;

  factory CertifiedMail.fromJson(Json j) => CertifiedMail(
    kind: jString(j, 'kind'),
    part: (j['part'] as num?)?.toInt(),
    note: jString(j, 'note'),
    verified: jBool(j, 'verified'),
    attachments: asJsonList(j['attachments'])
        .map(AttachmentInfo.fromJson)
        .toList(),
  );
}

/// A mail attached to a message.
class AttachedMail {
  const AttachedMail({
    required this.subject,
    required this.from,
    required this.to,
    required this.cc,
    required this.date,
    required this.text,
    required this.html,
    required this.attachments,
    required this.remoteContentBlocked,
    required this.virusScan,
  });
  final String subject;
  final Person? from;
  final List<Person> to;
  final List<Person> cc;
  final DateTime? date;
  final String text;

  /// Sanitised server-side, like [MessageBody.html].
  final String? html;
  final List<AttachmentInfo> attachments;
  final bool remoteContentBlocked;
  final bool virusScan;

  factory AttachedMail.fromJson(Json j) {
    final html = jStringOrNull(j, 'html');
    return AttachedMail(
      subject: jStringOrNull(j, 'subject') ?? '',
      from: j['from'] is Map<String, dynamic>
          ? Person.fromJson(j['from'] as Json)
          : null,
      to: asJsonList(j['to']).map(Person.fromJson).toList(),
      cc: asJsonList(j['cc']).map(Person.fromJson).toList(),
      date: jDate(j, 'date'),
      text: jString(j, 'text'),
      html: (html == null || html.trim().isEmpty) ? null : html,
      attachments: asJsonList(j['attachments'])
          .map(AttachmentInfo.fromJson)
          .toList(),
      remoteContentBlocked: jBool(j, 'remote_content_blocked'),
      virusScan: jBool(j, 'virus_scan'),
    );
  }
}

/// Somebody named in a message.
@immutable
class Person {
  const Person(this.address, [this.name = '']);
  final String address;
  final String name;

  factory Person.fromJson(Json j) =>
      Person(jString(j, 'address'), jStringOrNull(j, 'name') ?? '');
}

/// Everybody a message names, and how it arrived (`Details` in
/// docs/dev/api.md).
@immutable
class MailDetails {
  const MailDetails({
    this.from,
    this.replyTo = const [],
    this.to = const [],
    this.cc = const [],
    this.bcc = const [],
    this.mailedBy,
    this.signedBy,
    this.tls,
  });
  final Person? from;
  final List<Person> replyTo;
  final List<Person> to;
  final List<Person> cc;
  final List<Person> bcc;

  /// Domains the receiving server confirmed; null when it did not.
  final String? mailedBy;
  final String? signedBy;

  /// Whether it arrived encrypted; null if unknown.
  final bool? tls;

  factory MailDetails.fromJson(Json j) {
    List<Person> people(String k) =>
        asJsonList(j[k]).map(Person.fromJson).toList();
    return MailDetails(
      from: j['from'] is Map<String, dynamic>
          ? Person.fromJson(j['from'] as Json)
          : null,
      replyTo: people('reply_to'),
      to: people('to'),
      cc: people('cc'),
      bcc: people('bcc'),
      mailedBy: jStringOrNull(j, 'mailed_by'),
      signedBy: jStringOrNull(j, 'signed_by'),
      tls: j['tls'] is bool ? j['tls'] as bool : null,
    );
  }
}

/// What the server's virus scanner says about a file.
@immutable
class FileCheck {
  const FileCheck({required this.checked, this.virus});

  /// False where the scanner is down or refuses the file.
  final bool checked;

  /// The name of the virus, null if none is known in it.
  final String? virus;

  factory FileCheck.fromJson(Json j) => FileCheck(
    checked: jString(j, 'status') != 'unchecked',
    virus: jString(j, 'status') == 'infected' ? jString(j, 'virus') : null,
  );
}

/// An S/MIME or OpenPGP signature (`Signature` in docs/dev/api.md).
@immutable
class MessageSignature {
  const MessageSignature({
    required this.openPgp,
    required this.status,
    this.addresses = const [],
    this.name,
    this.issuer,
    this.key,
    this.keySource,
    this.signedAt,
  });

  /// Else S/MIME.
  final bool openPgp;

  /// `valid`, `other_address`, `unknown_signer`, `expired`, `revoked`,
  /// `no_key`, `changed`, `unsupported` or `encrypted`.
  final String status;
  final List<String> addresses;
  final String? name;
  final String? issuer;
  final String? key;

  /// `domain` or `keyserver`.
  final String? keySource;
  final DateTime? signedAt;

  /// The message may not be what its sender wrote.
  bool get warns =>
      const {'other_address', 'revoked', 'changed'}.contains(status);

  factory MessageSignature.fromJson(Json j) => MessageSignature(
    openPgp: jString(j, 'kind') == 'openpgp',
    status: jString(j, 'status', 'unsupported'),
    addresses: jStringList(j, 'addresses'),
    name: jStringOrNull(j, 'name'),
    issuer: jStringOrNull(j, 'issuer'),
    key: jStringOrNull(j, 'key'),
    keySource: jStringOrNull(j, 'key_source'),
    signedAt: DateTime.tryParse(jString(j, 'signed_at')),
  );
}

/// What became of a message encrypted with OpenPGP (`Encryption` in
/// docs/dev/api.md).
@immutable
class MailEncryption {
  const MailEncryption(this.status, this.subject);

  /// `opened`, `no_key`, `unprotected` or `damaged`.
  final String status;

  /// The real one, when only a stand-in travels in the open.
  final String? subject;

  bool get opened => status == 'opened';

  MailEncryption? get ifOpened => opened ? this : null;

  factory MailEncryption.fromJson(Json j) =>
      MailEncryption(jString(j, 'status'), jStringOrNull(j, 'subject'));
}

/// One of the user's own OpenPGP keys.
@immutable
class PgpKey {
  const PgpKey({
    required this.fingerprint,
    required this.addresses,
    required this.publicKey,
    this.madeAt,
  });
  final String fingerprint;
  final List<String> addresses;

  /// The half for others, armoured.
  final String publicKey;
  final DateTime? madeAt;

  factory PgpKey.fromJson(Json j) => PgpKey(
    fingerprint: jString(j, 'fingerprint'),
    addresses: jStringList(j, 'addresses'),
    publicKey: jString(j, 'public_key'),
    madeAt: DateTime.tryParse(jString(j, 'made_at')),
  );
}

/// Trust badge of a message (`Trust` in docs/dev/api.md).
@immutable
class Trust {
  const Trust(this.level, this.reasons);

  /// `suspicious`, `caution`, `normal` or `trusted`.
  final String level;
  final List<TrustReason> reasons;

  factory Trust.fromJson(Json j) => Trust(
    jString(j, 'level', 'normal'),
    asJsonList(j['reasons']).map(TrustReason.fromJson).toList(),
  );
}

@immutable
class TrustReason {
  const TrustReason(this.code, this.detail, this.weight);
  final String code;
  final String? detail;

  /// Negative for warnings, positive for reassurances.
  final int weight;

  factory TrustReason.fromJson(Json j) => TrustReason(
    jString(j, 'code'),
    jStringOrNull(j, 'detail'),
    (j['weight'] as num?)?.toInt() ?? 0,
  );
}

class SearchResult {
  const SearchResult({
    required this.threads,
    required this.highlight,
    this.canSearchMeaning = false,
    this.pending,
    this.begins = false,
  });
  final List<ThreadSummary> threads;
  final List<String> highlight;

  /// The server is set up for search by meaning.
  final bool canSearchMeaning;

  /// Set if these were found by meaning: how many messages it cannot find
  /// yet.
  final int? pending;

  /// Nothing has the words; these have longer ones that begin like them.
  final bool begins;

  factory SearchResult.fromJson(Json j) => SearchResult(
    threads: asJsonList(j['threads']).map(ThreadSummary.fromJson).toList(),
    highlight: jStringList(j, 'highlight'),
    canSearchMeaning: j['meaning'] == true,
    begins: j['begins'] == true,
    pending: switch (j['by_meaning']) {
      {'pending': final int n} => n,
      _ => null,
    },
  );
}

/// A composer upload riding along with a draft or message.
class Attachment {
  const Attachment({
    required this.uploadId,
    required this.filename,
    required this.contentType,
    required this.size,
    this.inline = false,
  });
  final String uploadId;
  final String filename;
  final String contentType;
  final int size;

  /// Shown in the HTML body (`cid:`), rather than attached.
  final bool inline;

  bool get isImage => contentType.startsWith('image/');

  /// From a draft or request (`upload_id`) or a fresh upload (`id`).
  factory Attachment.fromJson(Json j) => Attachment(
    uploadId: j['upload_id'] is String
        ? jString(j, 'upload_id')
        : jString(j, 'id'),
    filename: jString(j, 'filename'),
    contentType: jString(j, 'content_type'),
    size: j['size'] is int ? j['size'] as int : 0,
    inline: j['inline'] == true,
  );

  Json toJson() => {
    'upload_id': uploadId,
    'filename': filename,
    'content_type': contentType,
    'size': size,
    'inline': inline,
  };

  Attachment copyWith({bool? inline}) => Attachment(
    uploadId: uploadId,
    filename: filename,
    contentType: contentType,
    size: size,
    inline: inline ?? this.inline,
  );

  static List<Attachment> listFrom(Json j) => [
    for (final a in (j['attachments'] as List?) ?? const [])
      if (a is Map<String, dynamic>) Attachment.fromJson(a),
  ];
}

class SendRequest {
  const SendRequest({
    required this.accountId,
    required this.to,
    this.cc = const [],
    this.bcc = const [],
    required this.subject,
    required this.text,
    this.html,
    this.from,
    this.remindDays,
    this.askReceipt = false,
    this.trackOpens = false,
    this.draftOf,
    this.encrypt = false,
    this.inReplyToMessage,
    this.attachments = const [],
    this.format,
    this.source,
  });
  final String accountId;
  final List<String> to;
  final List<String> cc;
  final List<String> bcc;
  final String subject;
  final String text;
  final String? html;

  /// One of the account's other addresses to write from.
  final String? from;

  /// Bring it up again if nobody has answered this many days after sending.
  final int? remindDays;

  /// Ask the recipients to confirm that they read it.
  final bool askReceipt;

  /// Put a picture in that tells when the message is opened.
  final bool trackOpens;

  /// The draft in the account's Drafts this goes on with: it goes to Trash
  /// when this is sent.
  final String? draftOf;

  /// Encrypt to the keys of all recipients, and sign.
  final bool encrypt;
  final String? inReplyToMessage;
  final List<Attachment> attachments;

  /// Editing format and source, handed back by undo/edit.
  final String? format;
  final String? source;

  Json toJson() => {
    'account_id': accountId,
    'to': to,
    'cc': cc,
    'bcc': bcc,
    'subject': subject,
    'text': text,
    if (html != null) 'html': html,
    if (inReplyToMessage != null) 'in_reply_to_message': inReplyToMessage,
    if (attachments.isNotEmpty)
      'attachments': [for (final a in attachments) a.toJson()],
    'from': ?from,
    'remind_days': ?remindDays,
    if (askReceipt) 'ask_receipt': true,
    if (trackOpens) 'track_opens': true,
    'draft_of': ?draftOf,
    if (encrypt) 'encrypt': true,
    'format': ?format,
    'source': ?source,
  };

  /// The content `DELETE /outbox/{id}` hands back.
  factory SendRequest.fromJson(Json j) => SendRequest(
    accountId: jString(j, 'account_id'),
    to: jStringList(j, 'to'),
    cc: jStringList(j, 'cc'),
    bcc: jStringList(j, 'bcc'),
    subject: jString(j, 'subject'),
    text: jString(j, 'text'),
    html: jStringOrNull(j, 'html'),
    from: jStringOrNull(j, 'from'),
    remindDays: jInt(j, 'remind_days') > 0 ? jInt(j, 'remind_days') : null,
    askReceipt: jBool(j, 'ask_receipt'),
    trackOpens: jBool(j, 'track_opens'),
    draftOf: jStringOrNull(j, 'draft_of'),
    encrypt: jBool(j, 'encrypt'),
    inReplyToMessage: jStringOrNull(j, 'in_reply_to_message'),
    attachments: Attachment.listFrom(j),
    format: jStringOrNull(j, 'format'),
    source: jStringOrNull(j, 'source'),
  );
}

/// What `/send` answered: queued messages have an outbox id.
class SendResult {
  const SendResult({this.outboxId, this.sendAt});
  final String? outboxId;
  final DateTime? sendAt;

  factory SendResult.fromJson(Json j) => SendResult(
    outboxId: jStringOrNull(j, 'outbox_id'),
    sendAt: jDate(j, 'send_at'),
  );
}

enum OutboxStatus { pending, sending, failed }

class OutboxItem {
  const OutboxItem({
    required this.id,
    required this.accountId,
    required this.to,
    required this.subject,
    required this.sendAt,
    required this.status,
    this.lastError,
  });
  final String id;
  final String accountId;
  final List<String> to;
  final String subject;
  final DateTime? sendAt;
  final OutboxStatus status;
  final String? lastError;

  factory OutboxItem.fromJson(Json j) => OutboxItem(
    id: jString(j, 'id'),
    accountId: jString(j, 'account_id'),
    to: jStringList(j, 'to'),
    subject: jString(j, 'subject'),
    sendAt: jDate(j, 'send_at'),
    status: OutboxStatus.values.firstWhere(
      (s) => s.name == jString(j, 'status'),
      orElse: () => OutboxStatus.pending,
    ),
    lastError: jStringOrNull(j, 'last_error'),
  );
}

/// Identity providers the server can connect mailboxes through.
enum OAuthIdp {
  google('google'),
  microsoft('microsoft');

  const OAuthIdp(this.slug);
  final String slug;
}

class OAuthAdminConfig {
  const OAuthAdminConfig({
    required this.clientId,
    required this.configured,
    required this.redirectUri,
    this.tenant,
  });
  final String clientId;
  final bool configured;
  final String redirectUri;

  /// Entra ID tenant (Microsoft only).
  final String? tenant;

  factory OAuthAdminConfig.fromJson(Json j) => OAuthAdminConfig(
    clientId: jString(j, 'client_id'),
    configured: jBool(j, 'configured'),
    redirectUri: jString(j, 'redirect_uri'),
    tenant: j['tenant'] as String?,
  );
}

/// Parsed `data:` payload of the `/events` SSE stream.
sealed class ServerEvent {
  const ServerEvent();

  static ServerEvent? fromJson(Json j) => switch (jString(j, 'type')) {
    'changed' => ChangedEvent(jIntOrNull(j, 'seq_hint')),
    'account_status' => AccountStatusEvent(
      jString(j, 'account_id'),
      parseAccountStatus(jString(j, 'status')),
    ),
    'import_progress' => ImportProgressEvent(
      jString(j, 'account_id'),
      ImportProgress(done: jInt(j, 'done'), total: jIntOrNull(j, 'total')),
    ),
    'server_going_down' => const ServerGoingDownEvent(),
    'disk' => DiskEvent(
      DiskLevel.values.asNameMap()[jString(j, 'level')] ?? DiskLevel.ok,
      jInt(j, 'free_mb'),
    ),
    'backup' => BackupEvent(
      failing: j['failing'] == true,
      copyFailing: j['copy_failing'] == true,
    ),
    'clock' => ClockEvent(jInt(j, 'ahead_secs')),
    'update' => UpdateEvent(jStringOrNull(j, 'version')),
    'apps' => AppsEvent(
      version: jString(j, 'version'),
      url: jString(j, 'url'),
      files: [
        for (final f in asJsonList(j['files']))
          (name: jString(f, 'name'), url: jString(f, 'url')),
      ],
    ),
    'notice' => NoticeEvent(j['notice']),
    'prefs_changed' => PrefsChangedEvent(jInt(j, 'revision')),
    'outbox_status' => OutboxStatusEvent(
      jString(j, 'outbox_id'),
      jString(j, 'status'),
      jStringOrNull(j, 'error'),
    ),
    'changes_refused' => ChangesRefusedEvent(
      jString(j, 'account_id'),
      jInt(j, 'messages', 1),
      jString(j, 'error'),
    ),
    _ => null,
  };
}

class ChangedEvent extends ServerEvent {
  const ChangedEvent(this.seqHint);
  final int? seqHint;
}

class AccountStatusEvent extends ServerEvent {
  const AccountStatusEvent(this.accountId, this.status);
  final String accountId;
  final AccountStatus status;
}

class ImportProgressEvent extends ServerEvent {
  const ImportProgressEvent(this.accountId, this.progress);
  final String accountId;
  final ImportProgress progress;
}

/// Space on the server's disk: `low` warns admins, `full` stops new mail.
enum DiskLevel { ok, low, full }

class DiskEvent extends ServerEvent {
  const DiskEvent(this.level, this.freeMb);
  final DiskLevel level;

  /// For admins only; 0 otherwise.
  final int freeMb;
}

/// Backups fail, or copying them elsewhere does. Admins only.
class BackupEvent extends ServerEvent {
  const BackupEvent({this.failing = false, this.copyFailing = false});
  final bool failing;
  final bool copyFailing;
}

/// How far the server's clock is ahead; 0 when it is right. Admins only.
class ClockEvent extends ServerEvent {
  const ClockEvent(this.aheadSecs);
  final int aheadSecs;
}

/// A newer version of the server there is; null: none. Admins only.
class UpdateEvent extends ServerEvent {
  const UpdateEvent(this.version);
  final String? version;
}

/// The newest apps for phones and computers.
class AppsEvent extends ServerEvent {
  const AppsEvent({
    required this.version,
    required this.url,
    required this.files,
  });
  final String version;

  /// The page of the release.
  final String url;
  final List<({String name, String url})> files;
}

/// Something to notify the user about: what push messages say.
class NoticeEvent extends ServerEvent {
  const NoticeEvent(this.payload);
  final Object? payload;
}

class ServerGoingDownEvent extends ServerEvent {
  const ServerGoingDownEvent();
}

/// Another client (or this one) changed the synced UI preferences.
class PrefsChangedEvent extends ServerEvent {
  const PrefsChangedEvent(this.revision);
  final int revision;
}

/// The mail server would not move or delete messages.
class ChangesRefusedEvent extends ServerEvent {
  const ChangesRefusedEvent(this.accountId, this.messages, this.error);
  final String accountId;
  final int messages;
  final String error;
}

/// A queued message was sent, will be tried again, or failed.
class OutboxStatusEvent extends ServerEvent {
  const OutboxStatusEvent(this.outboxId, this.status, this.error);
  final String outboxId;

  /// `sent`, `retrying` or `failed`.
  final String status;
  final String? error;
}

/// `GET /prefs`: the synced UI preferences document and its revision.
class UiPrefsDoc {
  const UiPrefsDoc(this.revision, this.doc);
  final int revision;
  final Json doc;

  factory UiPrefsDoc.fromJson(Json j) => UiPrefsDoc(
    jInt(j, 'revision'),
    j['doc'] is Map<String, dynamic> ? j['doc'] as Json : <String, dynamic>{},
  );
}

/// A draft kept by Mailmux (`/drafts`), synced across its clients.
class Draft {
  const Draft({
    required this.id,
    this.accountId,
    required this.revision,
    this.createdAt,
    this.updatedAt,
    this.to = const [],
    this.cc = const [],
    this.bcc = const [],
    this.subject = '',
    this.text = '',
    this.html,
    this.from,
    this.remindDays,
    this.askReceipt = false,
    this.trackOpens = false,
    this.draftOf,
    this.encrypt = false,
    this.inReplyToMessage,
    this.attachments = const [],
    this.format,
    this.source,
    this.askedBy,
    this.newRecipients = const [],
  });

  final String id;
  final String? accountId;

  /// Bumped by the server on every save; sent back with the next update.
  final int revision;
  final DateTime? createdAt;
  final DateTime? updatedAt;
  final List<String> to;
  final List<String> cc;
  final List<String> bcc;
  final String subject;
  final String text;
  final String? html;

  /// One of the account's other addresses to write from.
  final String? from;

  /// Bring it up again if nobody has answered this many days after sending.
  final int? remindDays;

  /// Ask the recipients to confirm that they read it.
  final bool askReceipt;

  /// Put a picture in that tells when the message is opened.
  final bool trackOpens;

  /// The draft in the account's Drafts this goes on with: it goes to Trash
  /// when this is sent.
  final String? draftOf;

  /// Encrypt to the keys of all recipients, and sign.
  final bool encrypt;
  final String? inReplyToMessage;
  final List<Attachment> attachments;
  final String? format;
  final String? source;

  /// The assistant that asks to send this, if one does.
  final String? askedBy;

  /// With [askedBy]: addresses the user has never written to.
  final List<String> newRecipients;

  factory Draft.fromJson(Json j) => Draft(
    id: jString(j, 'id'),
    accountId: jStringOrNull(j, 'account_id'),
    revision: jInt(j, 'revision'),
    createdAt: jDate(j, 'created_at'),
    updatedAt: jDate(j, 'updated_at'),
    to: jStringList(j, 'to'),
    cc: jStringList(j, 'cc'),
    bcc: jStringList(j, 'bcc'),
    subject: jString(j, 'subject'),
    text: jString(j, 'text'),
    html: jStringOrNull(j, 'html'),
    from: jStringOrNull(j, 'from'),
    remindDays: jInt(j, 'remind_days') > 0 ? jInt(j, 'remind_days') : null,
    askReceipt: jBool(j, 'ask_receipt'),
    trackOpens: jBool(j, 'track_opens'),
    draftOf: jStringOrNull(j, 'draft_of'),
    encrypt: jBool(j, 'encrypt'),
    inReplyToMessage: jStringOrNull(j, 'in_reply_to_message'),
    attachments: Attachment.listFrom(j),
    format: jStringOrNull(j, 'format'),
    source: jStringOrNull(j, 'source'),
    askedBy: jStringOrNull(j, 'asked_by'),
    newRecipients: jStringList(j, 'new_recipients'),
  );

  Json toJson() => {
    'id': id,
    'account_id': accountId,
    'revision': revision,
    'created_at': createdAt?.toIso8601String(),
    'updated_at': updatedAt?.toIso8601String(),
    'to': to,
    'cc': cc,
    'bcc': bcc,
    'subject': subject,
    'text': text,
    'html': html,
    'in_reply_to_message': inReplyToMessage,
    'from': ?from,
    'remind_days': ?remindDays,
    if (askReceipt) 'ask_receipt': true,
    if (trackOpens) 'track_opens': true,
    'draft_of': ?draftOf,
    if (encrypt) 'encrypt': true,
    'attachments': [for (final a in attachments) a.toJson()],
    'format': ?format,
    'source': ?source,
  };
}

/// Body of `POST /drafts` and `PUT /drafts/{id}` (`DraftSave`).
class DraftSave {
  const DraftSave({
    this.accountId,
    this.to = const [],
    this.cc = const [],
    this.bcc = const [],
    this.subject = '',
    this.text = '',
    this.html,
    this.from,
    this.remindDays,
    this.askReceipt = false,
    this.trackOpens = false,
    this.draftOf,
    this.encrypt = false,
    this.inReplyToMessage,
    this.attachments = const [],
    this.format,
    this.source,
  });

  final String? accountId;
  final List<String> to;
  final List<String> cc;
  final List<String> bcc;
  final String subject;
  final String text;
  final String? html;

  /// One of the account's other addresses to write from.
  final String? from;

  /// Bring it up again if nobody has answered this many days after sending.
  final int? remindDays;

  /// Ask the recipients to confirm that they read it.
  final bool askReceipt;

  /// Put a picture in that tells when the message is opened.
  final bool trackOpens;

  /// The draft in the account's Drafts this goes on with: it goes to Trash
  /// when this is sent.
  final String? draftOf;

  /// Encrypt to the keys of all recipients, and sign.
  final bool encrypt;
  final String? inReplyToMessage;
  final List<Attachment> attachments;
  final String? format;
  final String? source;

  /// [revision] is the one this edit started from (updates only).
  Json toJson({int? revision}) => {
    'account_id': accountId,
    'revision': ?revision,
    'to': to,
    'cc': cc,
    'bcc': bcc,
    'subject': subject,
    'text': text,
    'html': html,
    'in_reply_to_message': inReplyToMessage,
    'from': ?from,
    'remind_days': ?remindDays,
    if (askReceipt) 'ask_receipt': true,
    if (trackOpens) 'track_opens': true,
    'draft_of': ?draftOf,
    if (encrypt) 'encrypt': true,
    'attachments': [for (final a in attachments) a.toJson()],
    'format': ?format,
    'source': ?source,
  };
}

/// `kind` of a push subscription.
enum PushKind {
  webpush,
  unifiedpush,

  /// A phone with a connection of its own.
  app;

  static PushKind? parse(String s) => switch (s) {
    'webpush' => PushKind.webpush,
    'unifiedpush' => PushKind.unifiedpush,
    'app' => PushKind.app,
    _ => null,
  };
}

/// Body of `POST /push/subscriptions`: the browser's
/// `PushSubscription.toJSON()` shape plus `kind` and a device name.
class PushSubscriptionRequest {
  const PushSubscriptionRequest({
    required this.kind,
    required this.endpoint,
    required this.p256dh,
    required this.auth,
    required this.deviceName,
  });

  final PushKind kind;
  final String endpoint;

  /// base64url P-256 public key and auth secret (RFC 8291).
  final String p256dh;
  final String auth;
  final String deviceName;

  Json toJson() => {
    'kind': kind.name,
    'endpoint': endpoint,
    'keys': {'p256dh': p256dh, 'auth': auth},
    'device_name': deviceName,
  };
}

/// A registered push device (`GET /push/subscriptions`). The endpoint is a
/// capability URL and is never returned.
class PushDevice {
  const PushDevice({
    required this.id,
    required this.kind,
    required this.deviceName,
    this.createdAt,
    this.lastSuccessAt,
    this.failures = 0,
  });

  final String id;
  final PushKind? kind;
  final String deviceName;
  final DateTime? createdAt;
  final DateTime? lastSuccessAt;
  final int failures;

  factory PushDevice.fromJson(Json j) => PushDevice(
    id: jString(j, 'id'),
    kind: PushKind.parse(jString(j, 'kind')),
    deviceName: jString(j, 'device_name'),
    createdAt: jDate(j, 'created_at'),
    lastSuccessAt: jDate(j, 'last_success_at'),
    failures: jInt(j, 'failures'),
  );
}

/// Result of `POST /push/test`.
class PushTestResult {
  const PushTestResult({required this.delivered, required this.failed});
  final int delivered;
  final int failed;

  factory PushTestResult.fromJson(Json j) => PushTestResult(
    delivered: jInt(j, 'delivered'),
    failed: jInt(j, 'failed'),
  );
}

/// Unread inbox conversations per account and group (`GET /unread`).
@immutable
class UnreadCounts {
  const UnreadCounts({
    this.total = 0,
    this.accounts = const {},
    this.groups = const {},
    this.addresses = const {},
    this.categories = const {},
    this.labels = const {},
  });

  factory UnreadCounts.fromJson(Json j) {
    Map<String, int> numbers(Json m) => {
      for (final e in m.entries)
        if (e.value is num) e.key: (e.value as num).toInt(),
    };
    Map<String, int> counts(String key) => numbers(jMap(j, key));
    return UnreadCounts(
      total: jInt(j, 'total'),
      accounts: counts('accounts'),
      groups: counts('groups'),
      addresses: {
        for (final e in jMap(j, 'addresses').entries)
          if (e.value is Json) e.key: numbers(e.value as Json),
      },
      categories: counts('categories'),
      labels: counts('labels'),
    );
  }

  final int total;
  final Map<String, int> accounts;
  final Map<String, int> groups;

  /// By account and address, for accounts with several.
  final Map<String, Map<String, int>> addresses;

  /// Unread conversations per inbox tab, over all accounts.
  final Map<String, int> categories;

  /// Unread conversations per Mailmux label id.
  final Map<String, int> labels;
}

/// What `POST /rules/import` did: rules made, filters left out and why,
/// and parts of made rules that could not be carried over.
class RuleImportResult {
  const RuleImportResult({
    required this.created,
    required this.skipped,
    required this.dropped,
  });

  factory RuleImportResult.fromJson(Json j) => RuleImportResult(
    created: asJsonList(j['created']).map(MailRule.fromJson).toList(),
    skipped: [
      for (final s in asJsonList(j['skipped']))
        (query: jString(s, 'query'), reason: jString(s, 'reason')),
    ],
    dropped: [
      for (final n in asJsonList(j['notes']))
        for (final d in (n['dropped'] as List? ?? const []))
          if (d is String) d,
    ],
  );

  final List<MailRule> created;
  final List<({String query, String reason})> skipped;
  final List<String> dropped;
}

/// One backup file on the server.
class BackupInfo {
  const BackupInfo({
    required this.name,
    required this.size,
    required this.createdAt,
  });
  final String name;
  final int size;
  final DateTime? createdAt;

  /// Why it was taken: `manual`, `pre-migrate` (before an upgrade) or
  /// empty for scheduled ones.
  String get tag {
    final m = RegExp(r'^mailmux-\d{8}T\d{6}Z-?(.*)\.mmbak$').firstMatch(name);
    return m?.group(1) ?? '';
  }

  factory BackupInfo.fromJson(Json j) => BackupInfo(
    name: jString(j, 'name'),
    size: jInt(j, 'size'),
    createdAt: jDate(j, 'created_at'),
  );
}

/// The server's version, and what is known about a newer one.
class UpdateStatus {
  const UpdateStatus({
    required this.current,
    required this.install,
    this.latest,
    this.checkedAt,
    this.checkFailed = false,
    this.checkDaily = true,
    this.last,
    this.previous,
  });
  final String current;

  /// button, native, docker or other: how this server is updated.
  final String install;
  final ServerRelease? latest;
  final DateTime? checkedAt;
  final bool checkFailed;
  final bool checkDaily;
  final UpdateProgress? last;

  /// The version to go back to.
  final String? previous;

  factory UpdateStatus.fromJson(Json j) => UpdateStatus(
    current: jString(j, 'current'),
    install: jString(j, 'install'),
    latest: switch (j['latest']) {
      final Json r => ServerRelease(
        version: jString(r, 'version'),
        url: jString(r, 'url'),
        notes: jString(r, 'notes'),
      ),
      _ => null,
    },
    checkedAt: jDate(j, 'checked_at'),
    checkFailed: jBool(j, 'check_failed'),
    checkDaily: jBool(j, 'check_daily'),
    last: switch (j['last']) {
      final Json p => UpdateProgress(
        status: jString(p, 'status'),
        step: jString(p, 'step'),
        from: jString(p, 'from'),
        to: jString(p, 'to'),
        at: DateTime.fromMillisecondsSinceEpoch(jInt(p, 'at') * 1000),
      ),
      _ => null,
    },
    previous: jStringOrNull(j, 'previous'),
  );
}

class ServerRelease {
  const ServerRelease({
    required this.version,
    required this.url,
    required this.notes,
  });
  final String version;
  final String url;
  final String notes;
}

class UpdateProgress {
  const UpdateProgress({
    required this.status,
    required this.step,
    required this.from,
    required this.to,
    required this.at,
  });

  /// running, done, failed or rolled_back
  final String status;

  /// What it is doing, or why it failed.
  final String step;
  final String from;
  final String to;
  final DateTime at;
}

class BackupStatus {
  const BackupStatus({
    required this.intervalHours,
    required this.keep,
    required this.dir,
    required this.backups,
    this.canCopy = false,
    this.copy,
  });

  /// 0 means scheduled backups are off.
  final int intervalHours;
  final int keep;
  final String dir;
  final List<BackupInfo> backups;

  /// False on an older server.
  final bool canCopy;

  /// Where each backup is copied to; null: nowhere.
  final BackupCopy? copy;

  factory BackupStatus.fromJson(Json j) => BackupStatus(
    intervalHours: jInt(j, 'interval_hours'),
    keep: jInt(j, 'keep'),
    dir: jString(j, 'dir'),
    backups: [
      for (final b in (j['backups'] as List? ?? const []))
        BackupInfo.fromJson(b as Json),
    ],
    canCopy: j.containsKey('copy'),
    copy: switch (j['copy']) {
      final Json c => BackupCopy.fromJson(c),
      _ => null,
    },
  );
}

/// The WebDAV folder or S3 bucket backups are copied to.
class BackupCopy {
  const BackupCopy({
    required this.s3,
    required this.url,
    required this.username,
    required this.region,
    required this.lastOk,
    required this.error,
  });

  final bool s3;
  final String url;
  final String username;
  final String region;
  final DateTime? lastOk;

  /// A code for why the last copy failed.
  final String? error;

  factory BackupCopy.fromJson(Json j) => BackupCopy(
    s3: jString(j, 'kind') == 's3',
    url: jString(j, 'url'),
    username: jString(j, 'username'),
    region: jString(j, 'region'),
    lastOk: jDate(j, 'last_ok'),
    error: jStringOrNull(j, 'error'),
  );
}

/// A conversation split or merged by hand.
class Arranged {
  const Arranged({required this.threadId, required this.undo});
  factory Arranged.fromJson(Map<String, dynamic> j) => Arranged(
    threadId: j['thread_id'] as String?,
    undo: (j['undo'] as Map).cast<String, dynamic>(),
  );
  final String? threadId;
  final Map<String, dynamic> undo;
}

/// A sent message to come up again when nobody answers.
class FollowUp {
  const FollowUp({
    required this.id,
    required this.subject,
    required this.recipients,
    required this.due,
    this.sentAt,
    this.raised = false,
    this.messageId,
    this.threadId,
  });

  final String id;
  final String subject;
  final List<String> recipients;
  final DateTime? sentAt;
  final DateTime due;

  /// Its time came and nobody had answered.
  final bool raised;

  /// Null until the sent copy has been synced.
  final String? messageId;
  final String? threadId;

  factory FollowUp.fromJson(Map<String, dynamic> j) => FollowUp(
    id: jString(j, 'id'),
    subject: jString(j, 'subject'),
    recipients: jStringList(j, 'recipients'),
    sentAt: jDate(j, 'sent_at'),
    due: jDate(j, 'due') ?? DateTime.now(),
    raised: jBool(j, 'raised'),
    messageId: jStringOrNull(j, 'message_id'),
    threadId: jStringOrNull(j, 'thread_id'),
  );
}

/// New mail to notify about (`/push/mail`).
@immutable
class MailNotice {
  const MailNotice({
    required this.messageId,
    required this.threadId,
    required this.accountId,
    required this.fromAddr,
    this.account = '',
    this.fromName = '',
    this.senderVerified = false,
    this.risky = false,
    this.subject = '',
    this.snippet = '',
    this.date,
    this.picture,
  });
  final String messageId;
  final String threadId;
  final String accountId;

  /// What the account goes by.
  final String account;
  final String fromAddr;
  final String fromName;
  final bool senderVerified;
  final bool risky;
  final String subject;
  final String snippet;
  final DateTime? date;

  /// The part of its first attached picture.
  final int? picture;

  String get sender => fromName.isEmpty ? fromAddr : fromName;

  factory MailNotice.fromJson(Json j) => MailNotice(
    messageId: jString(j, 'message_id'),
    threadId: jString(j, 'thread_id'),
    accountId: jString(j, 'account_id'),
    account: jString(j, 'account'),
    fromAddr: jString(j, 'from_addr'),
    fromName: jString(j, 'from_name'),
    senderVerified: jBool(j, 'sender_verified'),
    risky: jBool(j, 'risky'),
    subject: jString(j, 'subject'),
    snippet: jString(j, 'snippet'),
    date: jDate(j, 'date'),
    picture: j['picture'] == null ? null : jInt(j, 'picture'),
  );
}

/// One calendar of one of the user's calendar accounts.
typedef CalendarChoice = ({String target, String calendar});

/// What became of an event, and in which calendar.
typedef CalendarResult = ({String result, String calendar, String? movedFrom});
