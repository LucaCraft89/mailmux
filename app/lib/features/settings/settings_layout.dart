import 'package:material_ui/material_ui.dart';

/// Rows that belong together, as Android draws them: one block of rounded
/// pieces with small gaps.
class SettingsGroup extends StatelessWidget {
  const SettingsGroup({super.key, this.title, required this.rows});
  final String? title;
  final List<Widget> rows;

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    const big = Radius.circular(20), small = Radius.circular(4);
    return Padding(
      padding: const EdgeInsets.only(top: 12),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 2,
        children: [
          if (title case final title?)
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 4, 16, 6),
              child: Semantics(
                header: true,
                child: Text(
                  title,
                  style: t.textTheme.titleSmall?.copyWith(
                    color: t.colorScheme.primary,
                  ),
                ),
              ),
            ),
          for (final (i, r) in rows.indexed)
            Material(
              color: t.colorScheme.surfaceContainerHigh,
              clipBehavior: Clip.antiAlias,
              borderRadius: BorderRadius.vertical(
                top: i == 0 ? big : small,
                bottom: i == rows.length - 1 ? big : small,
              ),
              child: r,
            ),
        ],
      ),
    );
  }
}

/// A row that opens a page.
class SettingsRow extends StatelessWidget {
  const SettingsRow({
    super.key,
    required this.icon,
    required this.title,
    this.hint,
    required this.page,
    this.onBack,
  });
  final IconData icon;
  final String title;
  final String? hint;
  final WidgetBuilder page;
  final VoidCallback? onBack;

  @override
  Widget build(BuildContext context) => ListTile(
    leading: Icon(icon),
    title: Text(title),
    subtitle: hint == null ? null : Text(hint!),
    trailing: const Icon(Icons.chevron_right),
    onTap: () async {
      await Navigator.of(context).push(MaterialPageRoute<void>(builder: page));
      if (context.mounted) onBack?.call();
    },
  );
}

/// Space around something in a [SettingsGroup] that is no list tile.
class SettingsBox extends StatelessWidget {
  const SettingsBox({super.key, this.title, required this.child});
  final String? title;
  final Widget child;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.all(16),
    child: title == null
        ? child
        : Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(title!, style: Theme.of(context).textTheme.labelLarge),
              const SizedBox(height: 8),
              child,
            ],
          ),
  );
}

/// What something is, with the [button] that changes it: beside it, or below
/// where that leaves no room for the words.
class SettingsAction extends StatelessWidget {
  const SettingsAction({
    super.key,
    required this.icon,
    required this.title,
    this.hint,
    this.button,
  });
  final Widget icon;
  final String title;
  final String? hint;
  final Widget? button;

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context).textTheme;
    return LayoutBuilder(
      builder: (context, box) {
        final beside =
            box.maxWidth > MediaQuery.textScalerOf(context).scale(280);
        return Row(
          children: [
            icon,
            const SizedBox(width: 16),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(title, style: t.titleSmall),
                  if (hint case final hint?) Text(hint, style: t.bodySmall),
                  if (button case final button? when !beside)
                    Padding(
                      padding: const EdgeInsets.only(top: 8),
                      child: button,
                    ),
                ],
              ),
            ),
            if (button case final button? when beside) ...[
              const SizedBox(width: 8),
              button,
            ],
          ],
        );
      },
    );
  }
}

/// Scrolls [child] and can point out a place in it.
class SettingsScroll extends StatefulWidget {
  const SettingsScroll({
    super.key,
    this.targets = const [],
    required this.child,
  });

  /// What to [SettingsScrollState.show] once the page has come in.
  final List<String> targets;
  final Widget child;

  @override
  State<SettingsScroll> createState() => SettingsScrollState();
}

class SettingsScrollState extends State<SettingsScroll>
    with SingleTickerProviderStateMixin {
  final _page = GlobalKey();
  late final _mark = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 1800),
  );
  Rect? _marked;
  Animation<double>? _arrival;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (widget.targets.isEmpty || _arrival != null) return;
    _arrival = ModalRoute.of(context)?.animation ?? kAlwaysCompleteAnimation;
    if (_arrival!.isCompleted) {
      WidgetsBinding.instance.addPostFrameCallback((_) => show(widget.targets));
    } else {
      _arrival!.addStatusListener(_arrived);
    }
  }

  void _arrived(AnimationStatus status) {
    if (!status.isCompleted) return;
    _arrival!.removeStatusListener(_arrived);
    show(widget.targets);
  }

  @override
  void dispose() {
    _arrival?.removeStatusListener(_arrived);
    _mark.dispose();
    super.dispose();
  }

  /// Scrolls to the first of [targets], keys, that is there, and marks it for
  /// a moment.
  Future<void> show(List<String> targets) async {
    final root = _page.currentContext;
    if (!mounted || root == null) return;
    Element? found;
    for (final t in targets) {
      final key = Key(t);
      void look(Element e) {
        if (found != null) return;
        if (e.widget.key == key) {
          found = e;
        } else {
          e.visitChildren(look);
        }
      }

      root.visitChildElements(look);
      if (found != null) break;
    }
    final at = found;
    if (at == null) return;
    await Scrollable.ensureVisible(
      at,
      alignment: 0.2,
      duration: const Duration(milliseconds: 300),
      curve: Curves.easeInOutCubicEmphasized,
    );
    if (!mounted || !at.mounted) return;
    final box = at.findRenderObject()! as RenderBox;
    final page = _page.currentContext!.findRenderObject()! as RenderBox;
    setState(
      () =>
          _marked = (box.localToGlobal(Offset.zero, ancestor: page) & box.size)
              .inflate(6),
    );
    await _mark.forward(from: 0).orCancel.catchError((_) {});
    if (mounted) setState(() => _marked = null);
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    return SingleChildScrollView(
      child: Stack(
        key: _page,
        children: [
          widget.child,
          if (_marked case final r?)
            Positioned.fromRect(
              rect: r,
              child: IgnorePointer(
                child: FadeTransition(
                  opacity: CurvedAnimation(
                    parent: ReverseAnimation(_mark),
                    curve: Curves.easeOut,
                  ),
                  child: DecoratedBox(
                    decoration: BoxDecoration(
                      color: cs.primary.withValues(alpha: 0.12),
                      border: Border.all(color: cs.primary, width: 2),
                      borderRadius: BorderRadius.circular(12),
                    ),
                  ),
                ),
              ),
            ),
        ],
      ),
    );
  }
}
