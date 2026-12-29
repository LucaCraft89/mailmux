import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'outside_requests_none.dart'
    if (dart.library.io) 'outside_requests_io.dart'
    as impl;

/// A file another app shared. [bytes] null: it could not be read.
typedef OutsideFile = ({String name, String type, Uint8List? bytes});

/// A message another app asks for: an email address that was tapped, or
/// something shared with Mailmux.
class OutsideRequest {
  const OutsideRequest({
    this.to = const [],
    this.cc = const [],
    this.bcc = const [],
    this.subject = '',
    this.text = '',
    this.files = const [],
  });

  /// What a `mailto:` link asks for (RFC 6068). Null if it is none. Only
  /// fields that the composer shows: a link cannot name files to attach.
  static OutsideRequest? parse(String link) {
    final i = link.indexOf(':');
    if (i < 0 || link.substring(0, i).toLowerCase() != 'mailto') return null;
    var rest = link.substring(i + 1);
    if (rest.contains('#')) rest = rest.substring(0, rest.indexOf('#'));
    final q = rest.indexOf('?');
    final to = _addresses(q < 0 ? rest : rest.substring(0, q));
    final cc = <String>[], bcc = <String>[];
    var subject = '', text = '';
    if (q >= 0) {
      for (final field in rest.substring(q + 1).split('&')) {
        final eq = field.indexOf('=');
        if (eq < 0) continue;
        final value = field.substring(eq + 1);
        switch (field.substring(0, eq).toLowerCase()) {
          case 'to':
            to.addAll(_addresses(value));
          case 'cc':
            cc.addAll(_addresses(value));
          case 'bcc':
            bcc.addAll(_addresses(value));
          case 'subject':
            subject = singleLine(_decode(value));
          case 'body':
            text = _decode(value).replaceAll('\r\n', '\n');
        }
      }
    }
    return OutsideRequest(
      to: to,
      cc: cc,
      bcc: bcc,
      subject: subject,
      text: text,
    );
  }

  final List<String> to;
  final List<String> cc;
  final List<String> bcc;
  final String subject;
  final String text;
  final List<OutsideFile> files;

  /// A plus sign is a plus sign here. Broken escapes stay as they are.
  static String _decode(String s) {
    try {
      return Uri.decodeComponent(s);
    } catch (_) {
      return s;
    }
  }

  static String singleLine(String s) =>
      s.replaceAll(RegExp(r'[\x00-\x1f\x7f]+'), ' ').trim();

  static List<String> _addresses(String s) => [
    for (final a in s.split(','))
      if (singleLine(_decode(a)) case final x when x.isNotEmpty) x,
  ];
}

/// Hands over what other apps asked for, once each.
abstract class OutsideRequests {
  /// Null: nothing. Waits for shared files to be there.
  Future<OutsideRequest?> take();

  /// Calls [f] when there may be one while the app is in front. Null: stop.
  void listen(VoidCallback? f);
}

final outsideRequestsProvider = Provider<OutsideRequests?>(
  (ref) => impl.outsideRequests(),
);
