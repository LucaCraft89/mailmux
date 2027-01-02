import 'package:flutter/widgets.dart';

import '../core/api/api_error.dart';
import 'gen/app_localizations.dart';

export 'gen/app_localizations.dart';

extension L10nX on BuildContext {
  AppLocalizations get l10n => AppLocalizations.of(this);
}

extension SubjectX on AppLocalizations {
  /// The subject for lists and notifications. Encrypted mail has "..." in its
  /// place, and nothing to preview.
  String subjectOf(String subject, String snippet) => switch (subject.trim()) {
    '' => noSubject,
    '...' || '…' when snippet.isEmpty => encryptedSubject,
    _ => subject,
  };
}

/// User-facing text for an error. Server messages are shown only where they
/// are meant for users (validation, provider rejections).
String describeError(AppLocalizations l, Object error) {
  if (error is! ApiException) return l.errorUnexpected;
  return switch (error) {
    NetworkException() => l.errorNetwork,
    UnauthorizedException() => l.errorUnauthorized,
    ForbiddenException() => l.errorForbidden,
    NotFoundException() => l.errorNotFound,
    RateLimitedException() => l.errorRateLimited,
    UpstreamException(:final message)
        when message.contains('mail_file_missing') =>
      l.errorMailFile,
    UpstreamException(:final message) => l.errorUpstream(message),
    TotpRequiredException() => l.loginTotpPrompt,
    UntrustedCertificateException() => l.certUntrustedTitle,
    BadRequestException(message: 'password_required') => l.passwordRequired,
    BadRequestException(message: 'google_calendar_auth') =>
      l.calendarErrorGoogle('Google'),
    BadRequestException(message: 'outlook_calendar_auth') =>
      l.calendarErrorGoogle('Outlook'),
    BadRequestException(message: 'sso_unreachable') => l.ssoUnreachable,
    BadRequestException(:final message) =>
      cardDavError(l, message) ??
          encryptError(l, message) ??
          (message.isEmpty ? l.errorUnexpected : message),
    ConflictException(:final message) => message,
    TooLargeException() => l.errorTooLarge,
    ServerException(statusCode: 507) => l.errorDiskFull,
    ServerException() => l.errorServer,
  };
}

/// Message for a `carddav_*` or `caldav_*` code from the server, null for anything else.
String? cardDavError(AppLocalizations l, String code) => switch (code) {
  'carddav_url' || 'caldav_url' => l.cardDavErrorUrl,
  'carddav_auth' || 'caldav_auth' => l.cardDavErrorAuth,
  'carddav_unreachable' || 'caldav_unreachable' => l.cardDavErrorUnreachable,
  'carddav_not_found' => l.cardDavErrorNotFound,
  'carddav_too_large' => l.cardDavErrorTooLarge,
  'carddav_server' => l.cardDavErrorServer,
  'carddav_refused' => l.cardDavErrorRefused,
  'caldav_not_found' => l.calendarErrorNotFound,
  'caldav_refused' => l.calendarErrorRefused,
  'caldav_server' || 'caldav_too_large' => l.calendarErrorServer,
  _ => null,
};

/// Why a message could not be encrypted, from the server's words; null for
/// anything else.
String? encryptError(AppLocalizations l, String message) {
  const noKey = 'pgp_no_key: ';
  final at = message.indexOf(noKey);
  if (at >= 0) return l.encryptMissing(message.substring(at + noKey.length));
  if (message.contains('pgp_own_key')) return l.encryptNoOwnKey;
  if (message.contains('encrypted_too_large')) return l.encryptTooLarge;
  return null;
}
