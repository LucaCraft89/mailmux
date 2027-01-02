import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../l10n/l10n.dart';

/// Whether the conversation with this id shows its find bar.
final findOpenProvider = NotifierProvider.autoDispose
    .family<FindOpen, bool, String>(FindOpen.new);

class FindOpen extends Notifier<bool> {
  FindOpen(this.threadId);
  final String threadId;

  @override
  bool build() => false;

  void set(bool open) => state = open;
}

/// What is looked for in the conversation below, for the mail to mark.
class FindHere extends InheritedWidget {
  const FindHere({
    super.key,
    required this.query,
    required this.messageId,
    required this.at,
    required this.step,
    required this.take,
    required this.onWhole,
    required super.child,
  });

  /// Empty: nothing.
  final String query;

  /// The match looked at: number [at] in this message.
  final String? messageId;
  final int at;

  /// Counts up whenever the user goes to a match.
  final int step;

  /// True the first time for each step: the match is to be scrolled to, but
  /// not again when the user has scrolled on since.
  final bool Function(int step) take;

  /// A message shows the older mail it quotes, or folds it away.
  final void Function(String messageId, bool whole) onWhole;

  static FindHere? maybeOf(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<FindHere>();

  @override
  bool updateShouldNotify(FindHere old) =>
      query != old.query ||
      messageId != old.messageId ||
      at != old.at ||
      step != old.step;
}

/// The match a message is to show; see [FindHere].
typedef FindAt = ({int n, int step, bool Function(int step) take});

class FindBar extends StatefulWidget {
  const FindBar({
    super.key,
    required this.focus,
    required this.at,
    required this.all,
    required this.searching,
    required this.more,
    required this.onQuery,
    required this.onStep,
    required this.onClose,
  });
  final FocusNode focus;

  /// Number [at] of [all], from 1.
  final int at;
  final int all;
  final bool searching;

  /// There are more than were counted.
  final bool more;
  final void Function(String query) onQuery;
  final void Function(int by) onStep;
  final VoidCallback onClose;

  @override
  State<FindBar> createState() => _FindBarState();
}

class _FindBarState extends State<FindBar> {
  final _text = TextEditingController();
  Timer? _soon;
  String _asked = '';

  @override
  void initState() {
    super.initState();
    widget.focus.addListener(_select);
    // Not while a menu it was opened from still closes.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) widget.focus.requestFocus();
    });
  }

  @override
  void dispose() {
    _soon?.cancel();
    widget.focus.removeListener(_select);
    _text.dispose();
    super.dispose();
  }

  void _select() {
    if (!widget.focus.hasFocus) return;
    _text.selection = TextSelection(
      baseOffset: 0,
      extentOffset: _text.text.length,
    );
  }

  void _ask() {
    _soon?.cancel();
    final q = _text.text.trim();
    if (q == _asked) return;
    _asked = q;
    widget.onQuery(q);
    setState(() {});
  }

  void _step(int by) =>
      _text.text.trim() == _asked ? widget.onStep(by) : _ask();

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final any = widget.all > 0;
    final said = _asked.isEmpty
        ? ''
        : any
        ? l.findAt(widget.at, '${widget.all}${widget.more ? '+' : ''}')
        : widget.searching
        ? '…'
        : l.findNone;
    return Material(
      key: const Key('findBar'),
      color: t.colorScheme.surfaceContainerHigh,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(16, 4, 4, 4),
        child: CallbackShortcuts(
          bindings: {
            const SingleActivator(LogicalKeyboardKey.escape): widget.onClose,
            const SingleActivator(LogicalKeyboardKey.enter, shift: true): () =>
                _step(-1),
          },
          child: Row(
            children: [
              Expanded(
                child: TextField(
                  key: const Key('findBar.text'),
                  controller: _text,
                  focusNode: widget.focus,
                  textInputAction: TextInputAction.search,
                  decoration: InputDecoration(
                    hintText: l.findInThread,
                    border: InputBorder.none,
                    isDense: true,
                  ),
                  onChanged: (_) {
                    _soon?.cancel();
                    _soon = Timer(const Duration(milliseconds: 250), _ask);
                  },
                  // Keeps the keyboard, for the next one.
                  onEditingComplete: () {},
                  onSubmitted: (_) => _step(1),
                ),
              ),
              const SizedBox(width: 8),
              Semantics(
                liveRegion: true,
                child: Text(
                  said,
                  key: const Key('findBar.at'),
                  style: t.textTheme.labelMedium,
                ),
              ),
              IconButton(
                key: const Key('findBar.previous'),
                tooltip: l.findPrevious,
                icon: const Icon(Icons.keyboard_arrow_up),
                onPressed: any ? () => _step(-1) : null,
              ),
              IconButton(
                key: const Key('findBar.next'),
                tooltip: l.findNext,
                icon: const Icon(Icons.keyboard_arrow_down),
                onPressed: any ? () => _step(1) : null,
              ),
              IconButton(
                key: const Key('findBar.close'),
                tooltip: l.close,
                icon: const Icon(Icons.close),
                onPressed: widget.onClose,
              ),
            ],
          ),
        ),
      ),
    );
  }
}
