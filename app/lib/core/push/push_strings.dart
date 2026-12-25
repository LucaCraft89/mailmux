import 'dart:ui' show Locale, PlatformDispatcher;

import '../../l10n/gen/app_localizations.dart';
import 'push_messages.dart';

/// Texts in the device's language, for where there is no `BuildContext`.
AppLocalizations deviceStrings() {
  final locale = PlatformDispatcher.instance.locale;
  final supported = AppLocalizations.supportedLocales.any(
    (l) => l.languageCode == locale.languageCode,
  );
  return lookupAppLocalizations(
    supported ? Locale(locale.languageCode) : const Locale('en'),
  );
}

PushStrings devicePushStrings() {
  final l = deviceStrings();
  return PushStrings(
    title: 'Mailmux',
    newMessages: l.pushNewMessages,
    needsReauth: l.pushNeedsReauth,
    test: l.pushTestBody,
    snoozeEnded: l.pushSnoozeEnded,
    noAnswer: l.pushNoAnswer,
    approvalNeeded: l.pushApprovalNeeded,
    digestReady: l.digestReady,
    notSent: l.pushNotSent,
    diskLow: l.pushDiskLow,
    diskFull: l.pushDiskFull,
    newLogin: l.pushNewLogin,
  );
}
