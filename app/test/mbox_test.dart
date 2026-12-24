import 'dart:convert';
import 'dart:math';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/core/files/mbox.dart';

Future<List<String>> _split(String s, {int piece = 7, int max = 1000}) async {
  final all = utf8.encode(s);
  Future<Uint8List> read(int a, int b) async =>
      Uint8List.sublistView(all, a, min(b, all.length));
  final out = <String>[];
  var end = 0;
  await for (final m in splitMail(read, all.length, piece: piece, max: max)) {
    expect(m.end, greaterThan(end));
    end = m.end;
    out.add(m.bytes == null ? 'too large' : utf8.decode(m.bytes!));
  }
  if (all.isNotEmpty) expect(end, all.length);
  return out;
}

void main() {
  const a =
      'From a@x Thu Dec 24 21:00:00 2026\nSubject: a\n\nFrom here on\n\n'
      'From now on it is easy\n\n';
  const b = 'From - Thu Dec 24 21:00:00 2026\r\nSubject: b\r\n\r\nx\r\n\r\n';
  const c = 'From \nSubject: c\n\nFrom b at 21:00:00\n';

  test('takes an mbox file apart, wherever its pieces end', () async {
    for (final piece in [1, 2, 3, 7, 40, 64, 5000]) {
      expect(await _split('$a$b$c', piece: piece), [a, b, c], reason: '$piece');
    }
  });

  test('any other file is one message', () async {
    const m = 'Subject: x\n\n$a';
    expect(await _split(m), [m]);
    expect(await _split('From: a@x\n\n$a'), ['From: a@x\n\n$a']);
    expect(await _split(''), isEmpty);
    expect(await _split(m, max: 10), ['too large']);
  });

  test('passes over a message that is too large', () async {
    final big = 'From - 1:00 2026\n\n${'0123456789\n' * 50}\n';
    for (final piece in [1, 7, 100, 5000]) {
      expect(await _split('$b$big$b', max: 100, piece: piece), [
        b,
        'too large',
        b,
      ], reason: '$piece');
    }
  });
}
