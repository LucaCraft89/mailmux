import 'dart:convert';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';
import 'dart:typed_data';

import 'package:web/web.dart' as web;

import '../api/json.dart';
import 'passkeys.dart';

Passkeys passkeys() => const _WebPasskeys();

/// Converts the JSON by hand: the browsers' own `parse…FromJSON` and
/// `toJSON` are missing from some that do have passkeys.
class _WebPasskeys implements Passkeys {
  const _WebPasskeys();

  @override
  bool get supported =>
      web.window.isSecureContext &&
      globalContext.has('PublicKeyCredential') &&
      web.window.navigator.has('credentials');

  @override
  Future<Json> create(Json options) async {
    final o = {
      ...options,
      'challenge': _bytes(options['challenge']),
      'user': {
        ...options['user'] as Json,
        'id': _bytes((options['user'] as Json)['id']),
      },
      'excludeCredentials': _ids(options['excludeCredentials']),
    };
    final c = await _run(
      () => web.window.navigator.credentials.create(
        web.CredentialCreationOptions(
          publicKey: o.jsify()! as web.PublicKeyCredentialCreationOptions,
        ),
      ),
    );
    final r = c.response as web.AuthenticatorAttestationResponse;
    return _result(c, {
      'attestationObject': _text(r.attestationObject),
      'clientDataJSON': _text(r.clientDataJSON),
      if (r.has('getTransports'))
        'transports': [for (final t in r.getTransports().toDart) t.toDart],
    });
  }

  @override
  Future<Json> get(Json options) async {
    final o = {
      ...options,
      'challenge': _bytes(options['challenge']),
      'allowCredentials': _ids(options['allowCredentials']),
    };
    final c = await _run(
      () => web.window.navigator.credentials.get(
        web.CredentialRequestOptions(
          publicKey: o.jsify()! as web.PublicKeyCredentialRequestOptions,
        ),
      ),
    );
    final r = c.response as web.AuthenticatorAssertionResponse;
    final user = r.userHandle;
    return _result(c, {
      'authenticatorData': _text(r.authenticatorData),
      'clientDataJSON': _text(r.clientDataJSON),
      'signature': _text(r.signature),
      'userHandle': user == null ? null : _text(user),
    });
  }

  Future<web.PublicKeyCredential> _run(
    JSPromise<web.Credential?> Function() prompt,
  ) async {
    web.Credential? c;
    try {
      c = await prompt().toDart;
    } catch (_) {
      // A DOMException: cancelled, timed out or refused by the device.
      throw const PasskeyCancelled();
    }
    if (c == null) throw const PasskeyCancelled();
    return c as web.PublicKeyCredential;
  }

  Json _result(web.PublicKeyCredential c, Json response) => {
    'id': c.id,
    'rawId': _text(c.rawId),
    'type': 'public-key',
    'response': response,
    'extensions': <String, Object?>{},
  };

  Uint8List _bytes(Object? v) =>
      base64Url.decode(base64Url.normalize(v! as String));

  List<Json> _ids(Object? list) => [
    for (final c in asJsonList(list)) {...c, 'id': _bytes(c['id'])},
  ];

  String _text(JSArrayBuffer b) =>
      base64Url.encode(b.toDart.asUint8List()).replaceAll('=', '');
}
