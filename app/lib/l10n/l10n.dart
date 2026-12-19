import 'package:flutter/widgets.dart';

import '../core/api/api_error.dart';
import 'gen/app_localizations.dart';

export 'gen/app_localizations.dart';

extension L10nX on BuildContext {
  AppLocalizations get l10n => AppLocalizations.of(this);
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
    UpstreamException(:final message) => l.errorUpstream(message),
    TotpRequiredException() => l.loginTotpPrompt,
    UntrustedCertificateException() => l.certUntrustedTitle,
    BadRequestException(message: 'password_required') => l.passwordRequired,
    BadRequestException(:final message) =>
      message.isEmpty ? l.errorUnexpected : message,
    ConflictException(:final message) => message,
    ServerException() => l.errorServer,
  };
}
