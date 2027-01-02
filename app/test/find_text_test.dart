import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/core/util/find_text.dart';

void main() {
  List<String> html(String html, String q) => [
    for (final f in findInHtml(html, [q])) html.substring(f.start, f.end),
  ];

  test('finds words as a reader sees them', () {
    expect(html('<p>Perché no? PERCHE&#769;</p>', 'perche'), [
      'Perché',
      'PERCHE&#769;',
    ]);
    expect(html('a &amp; b&nbsp;&lt;c', '& B <c'), ['&amp; b&nbsp;&lt;c']);
    expect(html('one  \n two<br>three', 'one two three'), [
      'one  \n two',
      '<br>',
      'three',
    ]);
    expect(html('it’s', "it's"), ['it’s']);
    expect(html('x', ' '), isEmpty);
    expect(html('a.c abc', 'a.c'), ['a.c']);
  });

  test('over tags in a line, but not from one paragraph to the next', () {
    const mail = '<p>The <b>inv</b>oice</p><p>is</p> here';
    final found = findInHtml(mail, ['invoice']);
    expect(countOf(found), 1);
    expect(
      markInHtml(mail, found),
      '<p>The <b><mark data-f="0">inv</mark></b>'
      '<mark data-f="0">oice</mark></p><p>is</p> here',
    );
    expect(html(mail, 'invoice is'), isEmpty);
  });

  test('not in tags, styles and what is hidden', () {
    const mail =
        '<style>p{color:red}</style><a title="red > x" href="red">a</a>'
        '<div style="display:none">red <div>red</div> red</div>'
        '<!-- red --><img alt="red"><span style="max-height:0px">red</span>'
        'Red';
    expect(html(mail, 'red'), ['Red']);
    expect(html('<p style="font-size:0.9em">red</p>', 'red'), ['red']);
  });

  test('in plain text, over a wrapped line', () {
    expect(findInText('see the\ninvoice\n\nnow', ['The Invoice']), [
      (n: 0, start: 4, end: 15),
    ]);
    expect(findInText('invoice\n\nnow', ['invoice now']), isEmpty);
    expect(countOf(findInText('ab ' * 3000, ['ab'])), maxFound);
  });

  test('a long mail takes no time', () {
    final mail = '<div><p>some words and more</p></div>' * 30000;
    final t = Stopwatch()..start();
    expect(countOf(findInHtml(mail, ['more'])), maxFound);
    expect(t.elapsedMilliseconds, lessThan(3000));
  });
}
