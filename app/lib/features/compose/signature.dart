import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:intl/intl.dart';

import '../../core/api/json.dart';
import '../../core/api/models.dart';
import '../../core/prefs/ui_prefs.dart';
import 'outgoing.dart';

/// Longest signature kept (the synced preferences have room for all).
const maxSignature = 2000;

/// An address's signature, written in Markdown. Synced
/// (`signatures.{account id}`, for another address of the account
/// `signatures.{account id}/{address}`).
class MailSignature {
  const MailSignature({this.text = '', this.reply});

  factory MailSignature.fromJson(Object? v) {
    final j = asJson(v);
    return MailSignature(
      text: jString(j, 'text'),
      reply: jStringOrNull(j, 'reply'),
    );
  }

  final String text;

  /// For replies and forwards: null for the same one, empty for none.
  final String? reply;

  bool get isEmpty => text.isEmpty && (reply ?? '').isEmpty;

  String pick({required bool reply}) => reply ? this.reply ?? text : text;

  /// As a merge patch: a null `reply` takes an earlier one out.
  Json toPatch() => {'text': text, 'reply': reply};
}

/// Where the signature of [account] is kept, or of another [address] of it.
String signatureKey(Account account, [String? address]) =>
    address == null || address.toLowerCase() == account.email.toLowerCase()
    ? account.id
    : '${account.id}/${address.toLowerCase()}';

/// The signature under mail from [address]: its own, else its account's.
/// [saved]: what is kept under a key.
MailSignature signatureOf(
  Object? Function(String key) saved,
  Account account,
  String? address,
) {
  final own = saved(signatureKey(account, address));
  return MailSignature.fromJson(own is Map ? own : saved(account.id));
}

/// By [signatureKey]. An empty one of another address stands for none; of
/// one that is not here, the account's counts.
final signaturesProvider = Provider<Map<String, MailSignature>>((ref) {
  final v = ref.watch(uiPrefsProvider.select((p) => p.at(['signatures'])));
  return {
    for (final e in asJson(v).entries) e.key: MailSignature.fromJson(e.value),
  };
});

/// Null: like the account's.
void saveSignature(
  WidgetRef ref,
  Account account,
  String? address,
  MailSignature? s,
) {
  final key = signatureKey(account, address);
  final none = s == null || (s.isEmpty && key == account.id);
  ref
      .read(uiPrefsProvider.notifier)
      .set(['signatures'], {key: none ? null : s.toPatch()});
}

/// The same for every address there is.
void saveSignatureEverywhere(
  WidgetRef ref,
  Iterable<Account> accounts,
  MailSignature s,
) {
  final saved = ref.read(signaturesProvider).keys;
  ref
      .read(uiPrefsProvider.notifier)
      .set(
        ['signatures'],
        {
          for (final k in saved)
            if (k.contains('/')) k: null,
          for (final a in accounts) a.id: s.isEmpty ? null : s.toPatch(),
        },
      );
}

/// [source] with `{name}`, `{email}` and `{date}` filled in.
String fillSignature(
  String source, {
  required Account account,
  required String userName,
  required String locale,
  DateTime? now,
}) => source.replaceAllMapped(
  RegExp(r'\{(name|email|date)\}'),
  (m) => switch (m[1]) {
    'name' => account.displayName.isNotEmpty ? account.displayName : userName,
    'email' => account.email,
    _ => DateFormat.yMMMMd(locale).format(now ?? DateTime.now()),
  },
);

/// What goes into a body written in [format]. Above a quote the usual `-- `
/// line is left out: mail programs hide or drop everything after it.
String signatureBlock(
  String filled,
  BodyFormat format, {
  required bool aboveQuote,
}) {
  final s = filled.trim();
  if (s.isEmpty) return '';
  if (format == BodyFormat.html) {
    final html = markdownToHtml(s).trim();
    return '<p><br></p>\n<div>${aboveQuote ? '' : '-- <br>\n'}$html</div>\n';
  }
  return aboveQuote ? '\n\n$s' : '\n\n-- \n$s\n';
}
