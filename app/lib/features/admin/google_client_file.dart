import 'dart:convert';
import 'dart:typed_data';

import 'package:file_picker/file_picker.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// The file that Google Cloud Console offers for an OAuth client
/// (`client_secret_….json`).
class GoogleClientFile {
  const GoogleClientFile(this.clientId, this.secret, this.redirectUris);
  final String clientId;
  final String secret;
  final List<String> redirectUris;

  /// Throws a [FormatException] for any other file. Its message is
  /// `not_web` for a client of another type than "Web application".
  factory GoogleClientFile.parse(Uint8List bytes) {
    final Object? j;
    try {
      j = jsonDecode(utf8.decode(bytes));
    } on FormatException {
      throw const FormatException('not_client');
    }
    if (j is Map && j['installed'] is Map) {
      throw const FormatException('not_web');
    }
    if (j
        case {
          'web':
              {
                'client_id': final String id,
                'client_secret': final String secret,
              } &&
              final Map<dynamic, dynamic> web,
        }
        when id.isNotEmpty && secret.isNotEmpty) {
      return GoogleClientFile(id, secret, [
        if (web['redirect_uris'] case final List<dynamic> uris)
          ...uris.whereType<String>(),
      ]);
    }
    throw const FormatException('not_client');
  }
}

final googleClientPickerProvider = Provider<Future<Uint8List?> Function()>(
  (ref) => () async {
    final files = await FilePicker.pickFiles(
      type: FileType.custom,
      allowedExtensions: const ['json'],
    );
    return files.firstOrNull?.xFile.readAsBytes();
  },
);
