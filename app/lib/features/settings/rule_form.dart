import '../../l10n/l10n.dart';

/// What a condition of a rule looks at.
enum RuleField {
  from('from', _text),
  to('to', _text),
  cc('cc', _text),
  subject('subject', _text),
  words(null, [RuleOp.contains, RuleOp.lacks]),
  attachment('has', [RuleOp.has, RuleOp.hasNone]),
  fileName('filename', [RuleOp.contains, RuleOp.lacks]),
  size(null, [RuleOp.larger, RuleOp.smaller]);

  const RuleField(this.operator, this.ops);

  /// Its word in the search language.
  final String? operator;
  final List<RuleOp> ops;

  static const _text = [
    RuleOp.contains,
    RuleOp.lacks,
    RuleOp.equals,
    RuleOp.differs,
  ];

  String label(AppLocalizations l) => switch (this) {
    from => l.ruleFieldFrom,
    to => l.ruleFieldTo,
    cc => l.ruleFieldCc,
    subject => l.ruleFieldSubject,
    words => l.ruleFieldWords,
    attachment => l.ruleFieldAttachment,
    fileName => l.ruleFieldFileName,
    size => l.ruleFieldSize,
  };
}

enum RuleOp {
  contains,
  lacks,
  equals,
  differs,
  has,
  hasNone,
  larger,
  smaller;

  bool get negative => this == lacks || this == differs || this == hasNone;
  bool get exact => this == equals || this == differs;

  String label(AppLocalizations l) => switch (this) {
    contains => l.ruleOpContains,
    lacks => l.ruleOpLacks,
    equals => l.ruleOpEquals,
    differs => l.ruleOpDiffers,
    has => l.ruleOpHas,
    hasNone => l.ruleOpHasNone,
    larger => l.ruleOpLarger,
    smaller => l.ruleOpSmaller,
  };
}

/// One line of the form. [text] can have several values with commas between
/// them: one of them is enough, or with a negative [op] none may be there.
class RuleCondition {
  const RuleCondition(this.field, this.op, [this.text = '']);
  final RuleField field;
  final RuleOp op;
  final String text;

  RuleCondition copyWith({RuleField? field, RuleOp? op, String? text}) {
    final f = field ?? this.field;
    final o = op ?? this.op;
    return RuleCondition(
      f,
      f.ops.contains(o) ? o : f.ops.first,
      text ?? this.text,
    );
  }

  List<String> get values => [
    for (final v in text.split(','))
      if (v.replaceAll(_quotes, '').trim() case final x when x.isNotEmpty) x,
  ];

  /// Nothing to look for yet.
  bool get isBlank => switch (field) {
    RuleField.attachment => false,
    RuleField.size => !RegExp(r'^\d{1,6}$').hasMatch(text.trim()),
    _ => values.isEmpty,
  };

  /// As a search; empty when it [isBlank].
  String get query {
    if (isBlank) return '';
    final minus = op.negative ? '-' : '';
    if (field == RuleField.attachment) return '${minus}has:attachment';
    if (field == RuleField.size) {
      return '${op == RuleOp.larger ? 'larger' : 'smaller'}:'
          '${int.parse(text.trim())}M';
    }
    final name = field.operator == null ? '' : '${field.operator}:';
    final vs = [for (final v in values) _quote(op.exact ? '=$v' : v)];
    return vs.length == 1
        ? '$minus$name${vs.single}'
        : '$minus$name(${vs.join(' OR ')})';
  }

  String describe(AppLocalizations l) => switch (field) {
    RuleField.attachment => '${field.label(l)}: ${op.label(l)}',
    RuleField.size => '${field.label(l)} ${op.label(l)} ${text.trim()} MB',
    _ => '${field.label(l)} ${op.label(l)} ${values.join(' ${l.ruleOr} ')}',
  };

  @override
  bool operator ==(Object other) =>
      other is RuleCondition &&
      other.field == field &&
      other.op == op &&
      other.text == text;

  @override
  int get hashCode => Object.hash(field, op, text);

  @override
  String toString() => '$field $op "$text"';
}

final _quotes = RegExp('["\u201C\u201D\u201E]');
final _plain = RegExp(
  r'^[\p{L}\p{N}@=._+][\p{L}\p{N}@=._+\-]*$',
  unicode: true,
);

String _quote(String v) =>
    _plain.hasMatch(v) && !const {'OR', 'AND', 'NOT'}.contains(v) ? v : '"$v"';

/// The conditions of a rule. The server knows them as one search.
class RuleForm {
  const RuleForm(this.conditions, {this.any = false});
  final List<RuleCondition> conditions;

  /// One of them is enough.
  final bool any;

  String get query => [
    for (final c in conditions)
      if (!c.isBlank) c.query,
  ].join(any ? ' OR ' : ' ');

  String describe(AppLocalizations l) => [
    for (final c in conditions)
      if (!c.isBlank) c.describe(l),
  ].join(any ? ' ${l.ruleOr} ' : ', ');

  /// Null when [query] says something that the form cannot show.
  static RuleForm? parse(String query) => _Parser(query).form();
}

/// What a rule looks for, in words where the form can say it.
String describeQuery(AppLocalizations l, String query) {
  if (query.trim().isEmpty) return l.ruleAllMail;
  final d = RuleForm.parse(query)?.describe(l) ?? '';
  return d.isEmpty ? query : d;
}

class _TooMuch implements Exception {}

class _Parser {
  _Parser(this.s);
  final String s;
  int i = 0;

  static final _space = RegExp(r'\s');
  static final _wordEnd = RegExp('[\\s(){}|"\u201C\u201D\u201E]');

  RuleForm? form() {
    try {
      final out = <RuleCondition>[];
      bool? any;
      _skip();
      while (i < s.length) {
        if (out.isNotEmpty) {
          final or = _or();
          if (any != null && any != or) return null;
          any = or;
        }
        out.add(_condition());
        _skip();
      }
      return RuleForm(out, any: any ?? false);
    } on _TooMuch {
      return null;
    }
  }

  void _skip() {
    while (i < s.length && _space.hasMatch(s[i])) {
      i++;
    }
  }

  bool _or() {
    if (!s.startsWith(RegExp(r'OR\s'), i)) return false;
    i += 3;
    _skip();
    return true;
  }

  String _word() {
    final end = s.indexOf(_wordEnd, i);
    final w = s.substring(i, end < 0 ? s.length : end);
    i += w.length;
    return w;
  }

  /// A value: a word or something in quotes.
  String _value({String start = '', required bool field}) {
    String v;
    if (start.isEmpty && i < s.length && s[i] == '"') {
      final end = s.indexOf(_quotes, i + 1);
      if (end < 0 || s[end] != '"') throw _TooMuch();
      v = s.substring(i + 1, end).trim();
      i = end + 1;
    } else {
      v = start.isEmpty ? _word() : start;
      if (v.isEmpty ||
          v.startsWith('-') ||
          const {'OR', 'AND', 'NOT'}.contains(v) ||
          (v.contains(':') && (!field || start.isEmpty))) {
        throw _TooMuch();
      }
    }
    // What stands right behind it would be a value of its own.
    if (i < s.length && !_space.hasMatch(s[i]) && s[i] != ')') throw _TooMuch();
    if (v.contains(',') ||
        (!field && !v.contains(RegExp(r'[\p{L}\p{N}]', unicode: true)))) {
      throw _TooMuch();
    }
    return v;
  }

  /// `(a OR b)`
  List<String> _group({required bool field}) {
    i++;
    final out = <String>[];
    while (true) {
      _skip();
      if (i >= s.length) throw _TooMuch();
      if (s[i] == ')') break;
      if (out.isNotEmpty && !_or()) throw _TooMuch();
      out.add(_value(field: field));
    }
    i++;
    if (out.isEmpty || (i < s.length && !_space.hasMatch(s[i]))) {
      throw _TooMuch();
    }
    return out;
  }

  RuleCondition _condition() {
    final not = s[i] == '-';
    if (not) i++;
    if (i >= s.length) throw _TooMuch();
    if (s[i] == '(') return _text(RuleField.words, _group(field: false), not);
    if (s[i] == '"') {
      return _text(RuleField.words, [_value(field: false)], not);
    }
    final w = _word();
    final colon = w.indexOf(':');
    if (colon < 0) {
      return _text(RuleField.words, [_value(start: w, field: false)], not);
    }
    final name = w.substring(0, colon).toLowerCase();
    final rest = w.substring(colon + 1);
    if (name == 'has' && rest.toLowerCase() == 'attachment') {
      return RuleCondition(
        RuleField.attachment,
        not ? RuleOp.hasNone : RuleOp.has,
      );
    }
    if (name == 'larger' || name == 'smaller') {
      final mb = RegExp(r'^(\d{1,6})[mM][bB]?$').firstMatch(rest);
      if (mb == null || not) throw _TooMuch();
      return RuleCondition(
        RuleField.size,
        name == 'larger' ? RuleOp.larger : RuleOp.smaller,
        '${int.parse(mb[1]!)}',
      );
    }
    final field = RuleField.values
        .where((f) => f.operator == name && f != RuleField.attachment)
        .firstOrNull;
    if (field == null) throw _TooMuch();
    if (rest.isEmpty && i < s.length && s[i] == '(') {
      return _text(field, _group(field: true), not);
    }
    if (rest.isEmpty && (i >= s.length || s[i] != '"')) throw _TooMuch();
    return _text(field, [_value(start: rest, field: true)], not);
  }

  RuleCondition _text(RuleField field, List<String> values, bool not) {
    bool whole(String v) => v.startsWith('=') && v.length > 1;
    final exact = field.ops.contains(RuleOp.equals) && whole(values.first);
    if (field.ops.contains(RuleOp.equals) &&
        values.any((v) => whole(v) != exact)) {
      throw _TooMuch();
    }
    return RuleCondition(field, switch ((exact, not)) {
      (false, false) => RuleOp.contains,
      (false, true) => RuleOp.lacks,
      (true, false) => RuleOp.equals,
      (true, true) => RuleOp.differs,
    }, [for (final v in values) exact ? v.substring(1).trim() : v].join(', '));
  }
}
