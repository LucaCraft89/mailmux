import 'package:flutter/widgets.dart';

/// Tells a screen reader the [name] of a switch or field whose name stands
/// beside it, which it would otherwise call only "switch" or "text field".
class NamedControl extends StatelessWidget {
  const NamedControl({super.key, required this.name, required this.child});
  final String name;
  final Widget child;

  @override
  Widget build(BuildContext context) => MergeSemantics(
    child: Semantics(label: name, child: child),
  );
}
