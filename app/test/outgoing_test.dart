import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/features/compose/body_editor.dart';
import 'package:mailmux/features/compose/outgoing.dart';
import 'package:material_ui/material_ui.dart';

const id1 = '01a28a65-45b3-7668-96f1-1906008fe8c1';
const id2 = '01a28a65-45b3-7668-96f1-1906008fe8c2';

const cat = Attachment(
  uploadId: id1,
  filename: 'cat.png',
  contentType: 'image/png',
  size: 3,
);
const pdf = Attachment(
  uploadId: id2,
  filename: 'notes.pdf',
  contentType: 'application/pdf',
  size: 4,
);

void main() {
  group('renderOutgoing', () {
    test('markdown renders HTML, keeps the source as text', () {
      final out = renderOutgoing(
        'Hi **there**\nsecond line\n\n```\nlet x = 1;\n```',
        BodyFormat.markdown,
        const [],
      );
      expect(out.html, contains('<strong>there</strong>'));
      expect(out.html, contains('<br'));
      expect(out.html, contains('<pre style='));
      expect(out.html, contains('let x = 1;'));
      expect(out.text, startsWith('Hi **there**'));
    });

    test('inline images become cid references; others stay attached', () {
      final out = renderOutgoing(
        'Look: ![cat.png](upload:$id1)',
        BodyFormat.markdown,
        const [cat, pdf],
      );
      expect(out.html, contains('src="cid:$id1@mailmux"'));
      expect(out.text, 'Look: [cat.png]');
      expect(out.attachments.map((a) => a.inline), [true, false]);
    });

    test('HTML source is sent as is with a text alternative', () {
      final out = renderOutgoing(
        '<p>Hello<br>world</p><ul><li>one</li></ul><img src="upload:$id1" alt="cat">',
        BodyFormat.html,
        const [cat],
      );
      expect(out.html, contains('cid:$id1@mailmux'));
      expect(out.text, contains('Hello\nworld'));
      expect(out.text, contains('• one'));
      expect(out.text, contains('[cat]'));
      expect(out.attachments.single.inline, isTrue);
    });

    test('plain text has no HTML and attaches everything', () {
      final out = renderOutgoing('a *b*', BodyFormat.plain, const [cat]);
      expect(out.html, isNull);
      expect(out.text, 'a *b*');
      expect(out.attachments.single.inline, isFalse);
    });
  });

  test('preview embeds known uploads as data URIs', () {
    final html = previewHtml(
      '![c](upload:$id1) ![d](upload:$id2)',
      BodyFormat.markdown,
      {
        id1: Uint8List.fromList([1, 2, 3]),
      },
      {id1: 'image/png'},
    );
    expect(html, contains('data:image/png;base64,AQID'));
    expect(html, isNot(contains('upload:')));
  });

  group('EditCommands', () {
    TextEditingController ctl(String text, int start, [int? end]) =>
        TextEditingController(text: text)
          ..selection = TextSelection(
            baseOffset: start,
            extentOffset: end ?? start,
          );

    test('bold wraps the selection, and again unwraps it', () {
      final c = ctl('make this bold', 5, 9);
      EditCommands(c, BodyFormat.markdown).bold();
      expect(c.text, 'make **this** bold');
      expect(c.selection.textInside(c.text), 'this');
      EditCommands(c, BodyFormat.markdown).bold();
      expect(c.text, 'make this bold');
    });

    test('bold with nothing selected inserts a placeholder', () {
      final c = ctl('x ', 2);
      EditCommands(c, BodyFormat.html).bold();
      expect(c.text, 'x <b>bold</b>');
      expect(c.selection.textInside(c.text), 'bold');
    });

    test('lists prefix every selected line and toggle off', () {
      final c = ctl('one\ntwo\nthree', 0, 13);
      EditCommands(c, BodyFormat.markdown).numbers();
      expect(c.text, '1. one\n2. two\n3. three');
      EditCommands(c, BodyFormat.markdown).numbers();
      expect(c.text, 'one\ntwo\nthree');
      final b = ctl('a\nb', 2);
      EditCommands(b, BodyFormat.markdown).bullets();
      expect(b.text, 'a\n- b');
    });

    test('a list starts above a signature, ready to type in', () {
      final c = ctl('\n\n-- \nAnna', 0);
      EditCommands(c, BodyFormat.markdown).bullets();
      expect(c.text, '- \n\n-- \nAnna');
      expect(c.selection, const TextSelection.collapsed(offset: 2));
      EditCommands(c, BodyFormat.markdown).bullets();
      expect(c.text, '\n\n-- \nAnna');
      expect(c.selection, const TextSelection.collapsed(offset: 0));
    });

    test('Enter goes on with a list, and ends it', () {
      String enter(String before, [String after = '']) {
        final old = TextEditingValue(
          text: '$before$after',
          selection: TextSelection.collapsed(offset: before.length),
        );
        final v = ContinueList().formatEditUpdate(
          old,
          TextEditingValue(
            text: '$before\n$after',
            selection: TextSelection.collapsed(offset: before.length + 1),
          ),
        );
        return v.text.replaceRange(v.selection.start, v.selection.end, '|');
      }

      expect(enter('- milk'), '- milk\n- |');
      expect(
        enter('a\n  9. milk', '\n\nAnna'),
        'a\n  9. milk\n  10. |\n\nAnna',
      );
      expect(enter('- milk\n- ', '\nx'), '- milk\n|\nx');
      expect(enter('> said'), '> said\n> |');
      expect(enter('-- '), '-- \n|');
      expect(enter('plain'), 'plain\n|');
      expect(enter(''), '\n|');
    });

    test('code block goes on its own lines', () {
      final c = ctl('before', 6);
      EditCommands(c, BodyFormat.markdown).codeBlock();
      expect(c.text, 'before\n```\n\n```\n');
      expect(c.selection.baseOffset, 'before\n```\n'.length);
    });

    test('links and images', () {
      final c = ctl('', 0);
      EditCommands(c, BodyFormat.markdown).link('docs', 'https://x.it');
      expect(c.text, '[docs](https://x.it)');
      final h = ctl('', 0);
      EditCommands(h, BodyFormat.html).image('a"b', id1);
      expect(h.text, '<img src="upload:$id1" alt="a&quot;b">');
    });
  });
}
