import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../theme/theme_controller.dart';

/// What was searched for on this device, the newest first. Signing out
/// forgets it.
final recentSearchesProvider = NotifierProvider<RecentSearches, List<String>>(
  RecentSearches.new,
);

class RecentSearches extends Notifier<List<String>> {
  static const _key = SessionController.kRecentSearches;
  static const _keep = 20;

  @override
  List<String> build() {
    final me = ref.watch(sessionProvider.select((s) => s.user?.id));
    return me == null
        ? const []
        : ref.read(sharedPreferencesProvider).getStringList(_key) ?? const [];
  }

  void add(String query) => _set([query, ...state.where((q) => q != query)]);
  void remove(String query) => _set([...state.where((q) => q != query)]);

  void _set(List<String> list) {
    state = [...list.take(_keep)];
    unawaited(ref.read(sharedPreferencesProvider).setStringList(_key, state));
  }
}

/// The last word of [text], which a suggestion would complete, without an
/// operator such as `from:` before it. Null inside quotes or brackets.
({String before, String operator, String word})? lastWord(String text) {
  if ('"'.allMatches(text).length.isOdd) return null;
  final start = text.lastIndexOf(RegExp(r'\s')) + 1;
  final last = text.substring(start);
  final m = RegExp(r'^(from:|to:|cc:|)([^:()"]*)$').firstMatch(last);
  if (m == null || last.startsWith('-')) return null;
  return (before: text.substring(0, start), operator: m[1]!, word: m[2]!);
}

/// Puts a filter such as `is:unread` in [text], or takes it out.
String toggleFilter(String text, String filter) {
  final words = [
    for (final w in text.trim().split(RegExp(r'\s+')))
      if (w.isNotEmpty) w,
  ];
  words.contains(filter)
      ? words.removeWhere((w) => w == filter)
      : words.add(filter);
  return words.isEmpty ? '' : '${words.join(' ')} ';
}

/// Below the search bar [child] while it has the focus: filters to tap,
/// recent searches, and people that fit what is typed.
class SearchSuggestions extends ConsumerStatefulWidget {
  const SearchSuggestions({
    super.key,
    required this.controller,
    required this.focus,
    required this.onSearch,
    required this.child,
  });
  final TextEditingController controller;
  final FocusNode focus;
  final ValueChanged<String> onSearch;
  final Widget child;

  @override
  ConsumerState<SearchSuggestions> createState() => _SearchSuggestionsState();
}

class _SearchSuggestionsState extends ConsumerState<SearchSuggestions> {
  final _panel = OverlayPortalController();
  final _link = LayerLink();
  Timer? _debounce;
  var _seq = 0;
  List<Contact> _people = const [];

  /// The row that Enter takes; -1: what is typed.
  var _highlight = -1;
  String _text = '';

  @override
  void initState() {
    super.initState();
    widget.focus.addListener(_onFocus);
    widget.controller.addListener(_onText);
  }

  @override
  void dispose() {
    widget.focus.removeListener(_onFocus);
    widget.controller.removeListener(_onText);
    _debounce?.cancel();
    super.dispose();
  }

  void _onFocus() {
    if (widget.focus.hasFocus) {
      _text = widget.controller.text;
      _highlight = -1;
      _panel.show();
    } else {
      _close();
    }
  }

  void _close() {
    _debounce?.cancel();
    _seq++;
    _people = const [];
    if (_panel.isShowing) _panel.hide();
  }

  void _onText() {
    final text = widget.controller.text;
    if (text == _text) return;
    _text = text;
    _highlight = -1;
    _debounce?.cancel();
    final seq = ++_seq;
    final word = lastWord(text)?.word ?? '';
    if (!widget.focus.hasFocus) return;
    if (!_panel.isShowing) _panel.show();
    setState(() {
      if (word.length < 2) _people = const [];
    });
    if (word.length < 2) return;
    _debounce = Timer(const Duration(milliseconds: 200), () async {
      try {
        final found = await ref.read(apiProvider).suggestContacts(word);
        if (!mounted || seq != _seq) return;
        setState(() {
          _people = [...found.where((c) => !c.isGroup).take(4)];
          _highlight = -1;
        });
      } on Exception {
        // Typing still works without them.
      }
    });
  }

  /// Icon, title, second line, what it searches for, and whether it can go.
  List<(IconData, String, String?, String, bool)> _rows(AppLocalizations l) {
    final typed = _text.trim().toLowerCase();
    final last = lastWord(_text);
    final recent = ref
        .read(recentSearchesProvider)
        .where((q) => q.toLowerCase() != typed)
        .where((q) => q.toLowerCase().contains(typed))
        .take(typed.isEmpty ? 6 : 3);
    return [
      for (final q in recent) (Icons.history, q, null, q, true),
      if (last != null)
        for (final c in _people)
          (
            Icons.person_outline,
            last.operator.isEmpty || last.operator == 'from:'
                ? l.searchFrom(c.name.isEmpty ? c.email : c.name)
                : l.searchTo(c.name.isEmpty ? c.email : c.name),
            c.name.isEmpty ? null : c.email,
            '${last.before}${last.operator.isEmpty ? 'from:' : last.operator}'
                '${c.email}',
            false,
          ),
    ];
  }

  void _search(String query) {
    widget.controller.text = query;
    widget.focus.unfocus();
    widget.onSearch(query);
  }

  KeyEventResult _onKey(FocusNode _, KeyEvent e) {
    if (e is KeyUpEvent || !_panel.isShowing) return KeyEventResult.ignored;
    final rows = _rows(context.l10n);
    final step = switch (e.logicalKey) {
      LogicalKeyboardKey.arrowDown => 1,
      LogicalKeyboardKey.arrowUp => -1,
      _ => 0,
    };
    if (step != 0 && rows.isNotEmpty) {
      setState(
        () => _highlight = (_highlight + step).clamp(-1, rows.length - 1),
      );
      return KeyEventResult.handled;
    }
    if (e.logicalKey == LogicalKeyboardKey.enter &&
        _highlight >= 0 &&
        _highlight < rows.length) {
      _search(rows[_highlight].$4);
      return KeyEventResult.handled;
    }
    if (e.logicalKey == LogicalKeyboardKey.escape) {
      _close();
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  Widget _suggestions(BuildContext context) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    ref.watch(recentSearchesProvider);
    final words = _text.trim().split(RegExp(r'\s+'));
    return Material(
      key: const Key('search.suggestions'),
      elevation: 3,
      color: cs.surfaceContainerHigh,
      borderRadius: BorderRadius.circular(20),
      clipBehavior: Clip.antiAlias,
      child: ListView(
        shrinkWrap: true,
        padding: const EdgeInsets.symmetric(vertical: 8),
        children: [
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            padding: const EdgeInsets.fromLTRB(12, 4, 12, 8),
            child: Row(
              spacing: 8,
              children: [
                for (final (filter, label) in [
                  ('is:unread', l.unreadThreadLabel),
                  ('has:attachment', l.hasAttachments),
                  ('is:starred', l.folderStarred),
                  ('newer_than:7d', l.digestWeek),
                  ('larger:5M', l.searchLarge),
                  ('has:note', l.searchNoted),
                ])
                  FilterChip(
                    key: Key('search.filter.$filter'),
                    label: Text(label),
                    selected: words.contains(filter),
                    onSelected: (_) {
                      final text = toggleFilter(_text, filter);
                      widget.controller.value = TextEditingValue(
                        text: text,
                        selection: TextSelection.collapsed(offset: text.length),
                      );
                    },
                  ),
              ],
            ),
          ),
          for (final (i, (icon, title, more, query, own)) in _rows(l).indexed)
            ListTile(
              key: Key('search.suggest.$query'),
              dense: true,
              selected: i == _highlight,
              selectedTileColor: cs.secondaryContainer,
              leading: Icon(icon),
              title: Text(title, maxLines: 1, overflow: TextOverflow.ellipsis),
              subtitle: more == null
                  ? null
                  : Text(more, maxLines: 1, overflow: TextOverflow.ellipsis),
              trailing: own
                  ? IconButton(
                      key: Key('search.forget.$query'),
                      tooltip: l.remove,
                      icon: const Icon(Icons.close, size: 18),
                      onPressed: () => ref
                          .read(recentSearchesProvider.notifier)
                          .remove(query),
                    )
                  : null,
              onTap: () => _search(query),
            ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) => Focus(
    canRequestFocus: false,
    skipTraversal: true,
    onKeyEvent: _onKey,
    child: CompositedTransformTarget(
      link: _link,
      child: LayoutBuilder(
        builder: (context, box) => OverlayPortal(
          controller: _panel,
          overlayChildBuilder: (overlay) {
            final media = MediaQuery.of(overlay);
            final room =
                media.size.height -
                media.padding.top -
                media.viewInsets.bottom -
                96;
            return Align(
              alignment: AlignmentDirectional.topStart,
              child: CompositedTransformFollower(
                link: _link,
                targetAnchor: Alignment.bottomLeft,
                offset: const Offset(0, 4),
                // Taps here count as inside the field, which keeps the focus.
                child: TextFieldTapRegion(
                  child: ConstrainedBox(
                    constraints: BoxConstraints(
                      minWidth: box.maxWidth,
                      maxWidth: box.maxWidth,
                      maxHeight: room.clamp(120, 420),
                    ),
                    child: _suggestions(overlay),
                  ),
                ),
              ),
            );
          },
          child: widget.child,
        ),
      ),
    ),
  );
}
