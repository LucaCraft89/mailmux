import 'package:flutter/painting.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/features/mail/mail_colors.dart';
import 'package:mailmux/features/mail/html_document.dart';

void main() {
  const night = Color(0xff121318);
  const day = Color(0xfffbf8ff);
  String? dark(String s) =>
      inThemeColors(s, background: night, text: const Color(0xffe3e1e9));

  test('plain mail loses its black on white', () {
    expect(dark('<p>Hi, color: red;</p>'), '<p>Hi, color: red;</p>');
    expect(
      dark(
        '<div style="color:rgb(0, 0, 0);background-color:#FFFFFF;margin:0">a</div>',
      ),
      '<div style="color:inherit;background:none;margin:0">a</div>',
    );
    expect(
      dark('<font color="black"><td bgcolor="#fff">a</td></font>'),
      '<font color="#e3e1e9"><td>a</td></font>',
    );
    expect(
      dark(
        '<style>p.MsoNormal{color:windowtext;border-color:red}</style><p>a</p>',
      ),
      '<style>p.MsoNormal{color:inherit;border-color:red}</style><p>a</p>',
    );
  });

  test('other text colours stay readable', () {
    final out = dark('<span style="color:#0000ff">a</span>')!;
    final hex = RegExp('#([0-9a-f]{6})').firstMatch(out)![1]!;
    final c = Color(0xff000000 | int.parse(hex, radix: 16));
    expect(c.b, greaterThan(0.9));
    expect(
      (c.computeLuminance() + .05) / (night.computeLuminance() + .05),
      greaterThan(4.4),
    );
    // Readable already.
    expect(
      dark('<span style="color:#ffcc00">a</span>'),
      '<span style="color:#ffcc00">a</span>',
    );
    expect(
      inThemeColors(
        '<span style="color:#1f497d">a</span>',
        background: day,
        text: const Color(0xff000000),
      ),
      '<span style="color:#1f497d">a</span>',
    );
  });

  test('mail with a look of its own is left alone', () {
    expect(dark('<td bgcolor="#1b4f9c">a</td>'), isNull);
    expect(dark('<p style="background:#eee url(x)">a</p>'), isNull);
    expect(dark('<style>.a{background-color:navy}</style>'), isNull);
    expect(dark('<img src="a"><img src="b"><img src="c">'), isNull);
    expect(dark('<table background="data:x"></table>'), isNull);
  });

  test('the document takes the colours of the app only when given', () {
    expect(buildSandboxedDocument('a'), contains('background:#fff;'));
    final d = buildSandboxedDocument(
      'a',
      colors: (background: night, text: day, link: const Color(0xffbbc3ff)),
    );
    expect(d, contains('background:#121318;color:#fbf8ff;'));
    expect(d, contains('a{color:#bbc3ff}'));
  });
}
