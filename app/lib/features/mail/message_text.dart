import 'package:material_ui/material_ui.dart';

import '../../l10n/l10n.dart';
import 'find_bar.dart';
import 'html_view.dart';
import 'quoted.dart';

export 'quoted.dart' show isForwardSubject;

/// What of a message shows: without [whole], the older mail it quotes is left
/// out. [cut] is where that begins, if there is any.
({String? html, String text, int? cut}) shownOf({
  required String? html,
  required String text,
  required bool fold,
  bool whole = false,
}) {
  if (!fold) return (html: html, text: text, cut: null);
  if (html != null) {
    final q = quoteInHtml(html);
    if (q == null || whole) return (html: html, text: text, cut: q?.start);
    // Words below what it quotes go on.
    final shown = html.replaceRange(q.start, q.end, '');
    return (html: shown, text: textOfHtml(shown), cut: q.start);
  }
  final cut = quoteStartText(text);
  return (
    html: null,
    text: cut == null || whole ? text : text.substring(0, cut).trimRight(),
    cut: cut,
  );
}

/// What a message says. The older mail that a reply carries at its end is
/// folded away behind a button.
class MessageText extends StatefulWidget {
  const MessageText({
    super.key,
    required this.html,
    required this.text,
    this.id,
    this.highlight = const [],
    this.fold = true,
    this.themed = true,
    this.bleed = false,
    this.wide = false,
  });
  final String? html;
  final String text;

  /// The message, where it can be searched ([FindHere]).
  final String? id;

  /// Words searched for.
  final List<String> highlight;
  final bool fold;

  /// See [MailHtmlView.themed].
  final bool themed;

  /// See [MailHtmlView.bleed] and [MailHtmlView.wide].
  final bool bleed;
  final bool wide;

  @override
  State<MessageText> createState() => _MessageTextState();
}

class _MessageTextState extends State<MessageText> {
  late ({String? html, String text, int? cut}) _shown;
  bool _all = false;

  @override
  void initState() {
    super.initState();
    _cut();
  }

  @override
  void didUpdateWidget(MessageText old) {
    super.didUpdateWidget(old);
    if (old.html != widget.html ||
        old.text != widget.text ||
        old.fold != widget.fold) {
      _cut();
    }
  }

  void _cut() => _shown = shownOf(
    html: widget.html,
    text: widget.text,
    fold: widget.fold,
    whole: _all,
  );

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final side = EdgeInsets.symmetric(horizontal: widget.bleed ? mailSide : 0);
    final find = widget.id == null ? null : FindHere.maybeOf(context);
    final needles = find == null || find.query.isEmpty
        ? widget.highlight
        : [find.query];
    final FindAt? at = find != null && find.messageId == widget.id
        ? (n: find.at, step: find.step, take: find.take)
        : null;
    final html = _shown.html;
    final body = html != null
        ? MailHtmlView(
            html: html,
            text: _shown.text,
            themed: widget.themed,
            bleed: widget.bleed,
            wide: widget.wide,
            needles: needles,
            at: at,
          )
        : Padding(
            padding: side,
            child: PlainTextBody(text: _shown.text, needles: needles, at: at),
          );
    if (_shown.cut == null) return body;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        body,
        Padding(
          padding: side,
          child: TextButton.icon(
            key: const Key('quotedText'),
            onPressed: () {
              setState(() {
                _all = !_all;
                _cut();
              });
              if (widget.id case final id?) find?.onWhole(id, _all);
            },
            icon: Icon(_all ? Icons.unfold_less : Icons.unfold_more, size: 18),
            label: Text(_all ? l.quotedHide : l.quotedShow),
          ),
        ),
      ],
    );
  }
}
