import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/util/emails.dart';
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
class RecipientField extends StatefulWidget {
  const RecipientField({
    super.key,
    required this.controller,
    required this.label,
    this.trailing,
  });
  final RecipientController controller;
  final String label;
  final Widget? trailing;

  @override
  State<RecipientField> createState() => _RecipientFieldState();
}

class _RecipientFieldState extends State<RecipientField> {
  final _focus = FocusNode();

  RecipientController get c => widget.controller;

  @override
  void initState() {
    super.initState();
    c.addListener(_rebuild);
    c.text.addListener(_onText);
    _focus.addListener(_onFocus);
    _focus.onKeyEvent = (node, event) {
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
    if (!_focus.hasFocus) c.commitPending();
    setState(() {});
  }

  void _rebuild() => setState(() {});

  void _onText() {
    final t = c.text.text;
    if (t.endsWith(',') ||
        t.endsWith(';') ||
        (t.endsWith(' ') && t.trim().contains('@') && !t.contains('<'))) {
      c.commitPending();
    }
    setState(() {});
  }

  @override
  void dispose() {
    c.removeListener(_rebuild);
    c.text.removeListener(_onText);
    _focus.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    final invalid = !c.allValid || (c.hasPendingInvalid && !_focus.hasFocus);
    return InputDecorator(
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
              child: TextField(
                controller: c.text,
                focusNode: _focus,
                keyboardType: TextInputType.emailAddress,
                decoration: const InputDecoration.collapsed(hintText: ''),
                onSubmitted: (_) {
                  c.commitPending();
                  _focus.requestFocus();
                },
              ),
            ),
          ),
        ],
      ),
    );
  }
}
