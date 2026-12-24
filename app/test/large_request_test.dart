import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:mailmux/core/api/api_client.dart';
import 'package:mailmux/core/api/api_error.dart';

void main() {
  final file = Uint8List.fromList(List.generate(2500000, (i) => i % 251));

  test('a large file goes in pieces, a lost one again', () async {
    final pieces = <String, Uint8List>{};
    var tries = 0;
    http.Request? last;
    final api = MailmuxApi(
      server: Uri.parse('https://mail.example.com'),
      token: 't',
      client: MockClient((req) async {
        if (req.headers.containsKey('X-Body-Parts')) {
          last = req;
          return http.Response(
            jsonEncode({'id': 'u', 'filename': 'a.pdf', 'size': 2500000}),
            200,
          );
        }
        if (++tries == 2) throw http.ClientException('dropped');
        pieces['p$tries'] = req.bodyBytes;
        return http.Response(jsonEncode({'id': 'p$tries'}), 200);
      }),
    );
    final a = await api.upload(
      file,
      filename: 'a.pdf',
      contentType: 'application/pdf',
    );
    expect(a.uploadId, 'u');
    expect(tries, 4);
    expect(pieces.values.every((p) => p.length < 1000000), isTrue);
    final sent = last!.headers['X-Body-Parts']!.split(',');
    expect(sent, ['p1', 'p3', 'p4']);
    expect([for (final id in sent) ...pieces[id]!], file);
    expect(last!.bodyBytes, isEmpty);
    expect(last!.headers['Content-Type'], startsWith('application/pdf'));
    expect(last!.url.queryParameters['filename'], 'a.pdf');
  });

  test('a small one goes whole; a refusal has its own error', () async {
    final api = MailmuxApi(
      server: Uri.parse('https://mail.example.com'),
      client: MockClient((req) async {
        expect(req.headers.containsKey('X-Body-Parts'), isFalse);
        return http.Response('<html>Request Entity Too Large</html>', 413);
      }),
    );
    await expectLater(
      api.putThemeFile('font', Uint8List(10)),
      throwsA(isA<TooLargeException>()),
    );
  });
}
