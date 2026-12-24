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
          // `untrusted_certificate:{imap|smtp}:{hex}`; older servers
          // send no service.
          final rest = message.substring(prefix.length);
          final i = rest.indexOf(':');
          return i < 0
              ? UntrustedCertificateException(rest)
              : UntrustedCertificateException(
                  rest.substring(i + 1),
                  service: rest.substring(0, i),
                );
        }
        return ConflictException(message);
      case 413:
        return const TooLargeException();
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
  const UntrustedCertificateException(this.fingerprint, {this.service})
    : super(409, 'untrusted_certificate');
  final String fingerprint;

  /// `imap` or `smtp`; null from servers that do not say.
  final String? service;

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

/// The language model did not answer; [code] says why (`ai_...`).
class AiException implements Exception {
  const AiException(this.code);
  final String code;
  @override
  String toString() => 'AiException($code)';
}

/// A proxy in front of the server refuses even a piece of a large request.
class TooLargeException extends ApiException {
  const TooLargeException() : super(413, 'too_large');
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
