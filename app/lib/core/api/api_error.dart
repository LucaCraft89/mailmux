/// Typed errors for the Mailmux API. The server answers non-2xx with
/// `{"error": "<message>"}`; [ApiException.fromResponse] maps status and
/// message to a subtype so the UI can react without string matching.
sealed class ApiException implements Exception {
  const ApiException(this.statusCode, this.message);

  /// HTTP status, or 0 when the request never reached the server.
  final int statusCode;

  /// Server-provided error message (never contains secrets).
  final String message;

  factory ApiException.fromResponse(int status, String message) {
    switch (status) {
      case 400:
        if (message == 'totp_required') return const TotpRequiredException();
        return BadRequestException(message);
      case 401:
        return UnauthorizedException(message);
      case 403:
        return ForbiddenException(message);
      case 404:
        return NotFoundException(message);
      case 409:
        const prefix = 'untrusted_certificate:';
        if (message.startsWith(prefix)) {
          return UntrustedCertificateException(
            message.substring(prefix.length),
          );
        }
        return ConflictException(message);
      case 429:
        return RateLimitedException(message);
      case 502:
        return UpstreamException(message);
      default:
        return ServerException(status, message);
    }
  }

  @override
  String toString() => 'ApiException($statusCode, $message)';
}

class BadRequestException extends ApiException {
  const BadRequestException(String message) : super(400, message);
}

/// Login needs a TOTP code: show the second step.
class TotpRequiredException extends ApiException {
  const TotpRequiredException() : super(400, 'totp_required');
}

class UnauthorizedException extends ApiException {
  const UnauthorizedException(String message) : super(401, message);
}

class ForbiddenException extends ApiException {
  const ForbiddenException(String message) : super(403, message);
}

/// Also used when an endpoint does not exist on an older server.
class NotFoundException extends ApiException {
  const NotFoundException(String message) : super(404, message);
}

class ConflictException extends ApiException {
  const ConflictException(String message) : super(409, message);
}

/// The IMAP/SMTP server presented an unknown certificate. Show
/// [fingerprint] (SHA-256 hex) and retry with it pinned on approval.
class UntrustedCertificateException extends ApiException {
  const UntrustedCertificateException(this.fingerprint)
    : super(409, 'untrusted_certificate');
  final String fingerprint;

  /// `AB:CD:...` grouping for display.
  String get displayFingerprint {
    final hex = fingerprint.replaceAll(':', '').toUpperCase();
    final parts = <String>[];
    for (var i = 0; i + 2 <= hex.length; i += 2) {
      parts.add(hex.substring(i, i + 2));
    }
    return parts.join(':');
  }
}

class RateLimitedException extends ApiException {
  const RateLimitedException(String message) : super(429, message);
}

/// The mail provider rejected the request (wrong IMAP password etc.).
class UpstreamException extends ApiException {
  const UpstreamException(String message) : super(502, message);
}

class ServerException extends ApiException {
  const ServerException(super.statusCode, super.message);
}

/// Network failure: DNS, refused connection, TLS, timeout, CORS on web.
class NetworkException extends ApiException {
  const NetworkException(String message) : super(0, message);
}
