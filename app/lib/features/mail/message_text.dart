import 'package:material_ui/material_ui.dart';

import '../../core/util/highlight.dart';
import '../../l10n/l10n.dart';
import 'html_view.dart';
import 'quoted.dart';

export 'quoted.dart' show isForwardSubject;

/// What a message says. The older mail that a reply carries at its end is
/// folded away behind a button.
class MessageText extends StatefulWidget {
  const MessageText({
    super.key,
    required this.html,
    required this.text,
    this.highlight = const [],
    this.fold = true,
    this.themed = true,
    this.bleed = false,
    this.wide = false,
  });
  final String? html;
  final String text;

  /// Words searched for; they show in plain text.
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
  int? _cut;

  /// Where the message goes on below what it quotes.
  int? _on;
  bool _all = false;

  @override
  void initState() {
    super.initState();
    _find();
  }

  @override
  void didUpdateWidget(MessageText old) {
    super.didUpdateWidget(old);
    if (old.html != widget.html ||
        old.text != widget.text ||
        old.fold != widget.fold) {
      _find();
    }
  }

  void _find() {
    final html = widget.html;
    if (html != null) {
      final q = widget.fold ? quoteInHtml(html) : null;
      _cut = q?.start;
      _on = q?.end;
    } else {
      _cut = widget.fold ? quoteStartText(widget.text) : null;
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final html = widget.html;
    final cut = _all ? null : _cut;
    final side = EdgeInsets.symmetric(horizontal: widget.bleed ? mailSide : 0);
    final Widget body;
    if (html != null) {
      final shown = cut == null ? html : html.replaceRange(cut, _on, '');
      body = MailHtmlView(
        html: shown,
        themed: widget.themed,
        bleed: widget.bleed,
        wide: widget.wide,
        text: cut == null ? widget.text : textOfHtml(shown),
      );
    } else {
      final shown = cut == null
          ? widget.text
          : widget.text.substring(0, cut).trimRight();
      body = Padding(
        padding: side,
        child: PlainTextBody(
          text: shown,
          highlight: widget.highlight.isEmpty
              ? null
              : highlightSpans(
                  shown,
                  widget.highlight,
                  TextStyle(
                    backgroundColor: cs.tertiaryContainer,
                    color: cs.onTertiaryContainer,
                  ),
                ),
        ),
      );
    }
    if (_cut == null) return body;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        body,
        Padding(
          padding: side,
          child: TextButton.icon(
            key: const Key('quotedText'),
            onPressed: () => setState(() => _all = !_all),
            icon: Icon(_all ? Icons.unfold_less : Icons.unfold_more, size: 18),
            label: Text(_all ? l.quotedHide : l.quotedShow),
          ),
        ),
      ],
    );
  }
}
