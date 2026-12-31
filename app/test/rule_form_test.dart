import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/features/settings/rule_form.dart';

void main() {
  RuleCondition c(RuleField f, RuleOp o, [String t = '']) =>
      RuleCondition(f, o, t);

  test('the form as a search, and back', () {
    final cases = {
      'from:aliexpress -subject:(order OR shipped OR "on its way")': RuleForm([
        c(RuleField.from, RuleOp.contains, 'aliexpress'),
        c(RuleField.subject, RuleOp.lacks, 'order, shipped, on its way'),
      ]),
      'from:=shop@x.example OR subject:"=50% off"': RuleForm([
        c(RuleField.from, RuleOp.equals, 'shop@x.example'),
        c(RuleField.subject, RuleOp.equals, '50% off'),
      ], any: true),
      '-to:(=a@x.example OR =b@x.example) invoice -"no reply"': RuleForm([
        c(RuleField.to, RuleOp.differs, 'a@x.example, b@x.example'),
        c(RuleField.words, RuleOp.contains, 'invoice'),
        c(RuleField.words, RuleOp.lacks, 'no reply'),
      ]),
      'has:attachment -filename:pdf larger:5M': RuleForm([
        c(RuleField.attachment, RuleOp.has),
        c(RuleField.fileName, RuleOp.lacks, 'pdf'),
        c(RuleField.size, RuleOp.larger, '5'),
      ]),
      '(a OR b) -has:attachment': RuleForm([
        c(RuleField.words, RuleOp.contains, 'a, b'),
        c(RuleField.attachment, RuleOp.hasNone),
      ]),
      'subject:"OR" subject:"-x" subject:"a:b"': RuleForm([
        c(RuleField.subject, RuleOp.contains, 'OR'),
        c(RuleField.subject, RuleOp.contains, '-x'),
        c(RuleField.subject, RuleOp.contains, 'a:b'),
      ]),
      '': const RuleForm([]),
    };
    for (final MapEntry(key: q, value: f) in cases.entries) {
      expect(f.query, q);
      final back = RuleForm.parse(q)!;
      expect(back.conditions, f.conditions, reason: q);
      expect(back.any, f.any, reason: q);
    }
  });

  test('empty lines and stray quotes do no harm', () {
    expect(
      RuleForm([
        c(RuleField.from, RuleOp.contains, ' , "" '),
        c(RuleField.size, RuleOp.larger, 'x'),
        c(RuleField.subject, RuleOp.contains, 'say "hi" (now)'),
      ]).query,
      'subject:"say hi (now)"',
    );
  });

  test('a search the form cannot show stays a search', () {
    for (final q in [
      'a OR b c',
      'a b OR c',
      '(a b)',
      '(a OR from:b)',
      'from:(a b)',
      'from:(a OR -b)',
      'from:(=a OR b)',
      '{a b}',
      'a|b',
      'is:unread',
      'in:inbox x',
      'label:work',
      'larger:500K',
      '-larger:5M',
      'from:"a,b"',
      'from:',
      '-(a OR (b c))',
      'NOT a',
      '--a',
      'a AND b',
      'from:"open',
      'from:a"b"',
      'newer_than:3d',
      '(a',
    ]) {
      expect(RuleForm.parse(q), isNull, reason: q);
    }
  });
}
