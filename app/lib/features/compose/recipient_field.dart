import 'dart:async';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../core/util/emails.dart';
import '../../core/widgets/named_control.dart';
import '../../l10n/l10n.dart';

/// Holds the committed recipient chips plus the text being typed.
class RecipientController extends ChangeNotifier {
  RecipientController([List<String> initial = const []])
    : _items = [...initial];

  final List<String> _items;
  final text = TextEditingController();

  List<String> get items => List.unmodifiable(_items);
  List<String> get addresses => _items.where(isValidEmail).toList();
  bool get allValid => _items.every(isValidEmail);
  bool get hasPendingInvalid =>
      text.text.trim().isNotEmpty && !isValidEmail(text.text.trim());

  /// Turns typed text into chips. Returns true when something was added.
  bool commitPending() {
    final parts = splitAddresses(text.text);
    if (parts.isEmpty) return false;
    for (final p in parts) {
      if (!_items.any((x) => bareAddress(x) == bareAddress(p))) _items.add(p);
    }
    text.clear();
    notifyListeners();
    return true;
  }

  /// Replaces all chips and the typed text (e.g. loading a newer draft).
  void setItems(List<String> items) {
    _items
      ..clear()
      ..addAll(items);
    text.clear();
    notifyListeners();
  }

  /// Adds a chip (a picked suggestion) unless the address is already there.
  void add(String item) {
    if (!_items.any((x) => bareAddress(x) == bareAddress(item))) {
      _items.add(item);
    }
    text.clear();
    notifyListeners();
  }

  /// Adds several chips at once (a contact group), skipping ones there.
  void addAll(Iterable<String> items) {
    for (final item in items) {
      if (!_items.any((x) => bareAddress(x) == bareAddress(item))) {
        _items.add(item);
      }
    }
    text.clear();
    notifyListeners();
  }

  void remove(String item) {
    _items.remove(item);
    notifyListeners();
  }

  @override
  void dispose() {
    text.dispose();
    super.dispose();
  }
}

/// Chips input: comma, semicolon, space or Enter commits an address;
/// Backspace on an empty field removes the last chip. Invalid addresses are
/// shown as error chips and block sending.
typedef ContactSuggester = Future<List<Contact>> Function(String query);

class RecipientField extends StatefulWidget {
  const RecipientField({
    super.key,
    required this.controller,
    required this.label,
    this.trailing,
    this.suggest,
    this.onHide,
    this.autofocus = false,
  });
  final bool autofocus;
  final RecipientController controller;
  final String label;
  final Widget? trailing;

  /// Suggestions for the text being typed (arrow keys, Enter or Tab pick).
  final ContactSuggester? suggest;

  /// "Don't suggest" on a suggestion.
  final Future<void> Function(Contact contact)? onHide;

  @override
  State<RecipientField> createState() => _RecipientFieldState();
}

class _RecipientFieldState extends State<RecipientField> {
  final _focus = FocusNode();
  List<Contact> _suggestions = const [];
  int _highlight = 0;
  Timer? _debounce;
  int _seq = 0;

  RecipientController get c => widget.controller;

  @override
  void initState() {
    super.initState();
    c.addListener(_rebuild);
    c.text.addListener(_onText);
    _focus.addListener(_onFocus);
    _focus.onKeyEvent = (node, event) {
      if (_suggestions.isNotEmpty && event is! KeyUpEvent) {
        final k = event.logicalKey;
        if (k == LogicalKeyboardKey.arrowDown ||
            k == LogicalKeyboardKey.arrowUp) {
          final d = k == LogicalKeyboardKey.arrowDown ? 1 : -1;
          setState(() => _highlight = (_highlight + d) % _suggestions.length);
          return KeyEventResult.handled;
        }
        if (event is KeyDownEvent &&
            (k == LogicalKeyboardKey.enter ||
                k == LogicalKeyboardKey.numpadEnter ||
                k == LogicalKeyboardKey.tab)) {
          _pick(_suggestions[_highlight]);
          return KeyEventResult.handled;
        }
        if (event is KeyDownEvent && k == LogicalKeyboardKey.escape) {
          setState(() => _suggestions = const []);
          return KeyEventResult.handled;
        }
      }
      if (event is KeyDownEvent &&
          event.logicalKey == LogicalKeyboardKey.backspace &&
          c.text.text.isEmpty &&
          c.items.isNotEmpty) {
        c.remove(c.items.last);
        return KeyEventResult.handled;
      }
      return KeyEventResult.ignored;
    };
  }

  void _onFocus() {
    if (!_focus.hasFocus) {
      c.commitPending();
      _debounce?.cancel();
      _suggestions = const [];
    }
    setState(() {});
  }

  void _scheduleSuggest() {
    _debounce?.cancel();
    final q = c.text.text.trim();
    if (widget.suggest == null || q.isEmpty || !_focus.hasFocus) {
      _seq++;
      _suggestions = const [];
      return;
    }
    _debounce = Timer(const Duration(milliseconds: 150), () async {
      final seq = ++_seq;
      try {
        final found = await widget.suggest!(q);
        if (!mounted || seq != _seq || c.text.text.trim() != q) return;
        final taken = c.items.map(bareAddress).toSet();
        setState(() {
          _suggestions = [
            for (final f in found)
              if (f.isGroup || !taken.contains(f.email.toLowerCase())) f,
          ];
          _highlight = 0;
        });
      } on Exception {
        // Suggestions are a convenience; typing still works.
      }
    });
  }

  void _pick(Contact contact) {
    _debounce?.cancel();
    _seq++;
    setState(() => _suggestions = const []);
    final members = contact.members;
    if (members != null) {
      c.addAll(members);
    } else {
      c.add(contact.recipient);
    }
    _focus.requestFocus();
  }

  Future<void> _hide(Contact contact) async {
    setState(() => _suggestions = [..._suggestions]..remove(contact));
    _highlight = 0;
    await widget.onHide?.call(contact);
  }

  void _rebuild() => setState(() {});

  void _onText() {
    final t = c.text.text;
    if (t.endsWith(',') ||
        t.endsWith(';') ||
        (t.endsWith(' ') && t.trim().contains('@') && !t.contains('<'))) {
      c.commitPending();
    }
    _scheduleSuggest();
    setState(() {});
  }

  @override
  void dispose() {
    c.removeListener(_rebuild);
    c.text.removeListener(_onText);
    _debounce?.cancel();
    _focus.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final invalid = !c.allValid || (c.hasPendingInvalid && !_focus.hasFocus);
    final field = InputDecorator(
      isFocused: _focus.hasFocus,
      isEmpty: c.items.isEmpty && c.text.text.isEmpty,
      decoration: InputDecoration(
        labelText: widget.label,
        errorText: invalid ? l.recipientInvalid : null,
        suffixIcon: widget.trailing,
      ),
      child: Wrap(
        spacing: 6,
        runSpacing: 6,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          for (final r in c.items)
            InputChip(
              key: Key('chip.$r'),
              label: Text(r),
              backgroundColor: isValidEmail(r) ? null : cs.errorContainer,
              avatar: isValidEmail(r)
                  ? null
                  : Icon(
                      Icons.error_outline,
                      color: cs.onErrorContainer,
                      size: 18,
                    ),
              onDeleted: () => c.remove(r),
              deleteButtonTooltipMessage: l.remove,
            ),
          ConstrainedBox(
            constraints: const BoxConstraints(minWidth: 160),
            child: IntrinsicWidth(
              child: NamedControl(
                name: widget.label,
                child: TextField(
                  controller: c.text,
                  focusNode: _focus,
                  autofocus: widget.autofocus,
                  keyboardType: TextInputType.emailAddress,
                  decoration: const InputDecoration.collapsed(hintText: ''),
                  onSubmitted: (_) {
                    c.commitPending();
                    _focus.requestFocus();
                  },
                ),
              ),
            ),
          ),
        ],
      ),
    );
    // The field keeps its place whether there are suggestions or not: moved in
    // the tree it would be made anew, without the keyboard.
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      mainAxisSize: MainAxisSize.min,
      children: [
        field,
        // Taps on a suggestion count as inside the field: no unfocus, so
        // the half-typed text is not turned into a chip first.
        if (_suggestions.isNotEmpty)
          TextFieldTapRegion(
            child: Card(
              key: const Key('recipient.suggestions'),
              margin: const EdgeInsets.only(top: 4),
              clipBehavior: Clip.antiAlias,
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  for (final (i, s) in _suggestions.indexed)
                    ListTile(
                      key: Key('suggest.${s.email}'),
                      dense: true,
                      selected: i == _highlight,
                      selectedTileColor: cs.secondaryContainer,
                      leading: CircleAvatar(
                        radius: 14,
                        child: s.isGroup
                            ? const Icon(Icons.group_outlined, size: 16)
                            : Text(
                                (s.name.isNotEmpty ? s.name : s.email)
                                    .characters
                                    .first
                                    .toUpperCase(),
                              ),
                      ),
                      title: Text(
                        s.name.isNotEmpty ? s.name : s.email,
                        overflow: TextOverflow.ellipsis,
                      ),
                      subtitle: s.isGroup
                          ? Text(
                              l.cgroupMembers(s.members!.length),
                              overflow: TextOverflow.ellipsis,
                            )
                          : s.name.isNotEmpty
                          ? Text(s.email, overflow: TextOverflow.ellipsis)
                          : null,
                      trailing: widget.onHide == null || s.isGroup
                          ? null
                          : IconButton(
                              tooltip: l.dontSuggest,
                              icon: const Icon(Icons.close, size: 18),
                              onPressed: () => _hide(s),
                            ),
                      onTap: () => _pick(s),
                    ),
                ],
              ),
            ),
          ),
      ],
    );
  }
}
