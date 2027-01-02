import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/haptics.dart';
import '../../core/api/models.dart';
import '../../core/widgets/named_control.dart';
import '../../l10n/l10n.dart';
import '../accounts/address_marks.dart';
import '../accounts/accounts_controller.dart';
import '../mail/mail_actions.dart';
import '../mail/mail_controllers.dart';
import '../mail/mail_view.dart';
import '../../core/prefs/ui_prefs.dart';
import '../shell/home_shell.dart' show folderIcon, folderLabel;
import '../theme/theme_screen.dart' show ColorDialog;
import '../theme/theme_settings.dart';
import '../../core/widgets/page_column.dart';
import '../../core/widgets/sender_avatar.dart';

/// Swipes, row buttons, the conversation toolbar and the navigation list.
/// Everything here is synced to the user's other devices.
class CustomizeScreen extends ConsumerWidget {
  const CustomizeScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    return Scaffold(
      appBar: AppBar(title: Text(l.customize)),
      body: PageColumn(
        maxWidth: 760,
        child: ListView(
          padding: const EdgeInsets.fromLTRB(16, 0, 16, 32),
          children: const [
            MarksPanel(),
            _SwipePanel(),
            _HoverPanel(),
            _ToolbarPanel(),
            _NavPanel(),
          ],
        ),
      ),
    );
  }
}

class _Panel extends StatelessWidget {
  const _Panel({
    required this.title,
    required this.hint,
    required this.onReset,
    required this.child,
    this.resetKey,
  });
  final String title;
  final String hint;
  final VoidCallback? onReset;
  final Widget child;
  final Key? resetKey;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Padding(
      padding: const EdgeInsets.only(top: 16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Expanded(
                child: Padding(
                  padding: const EdgeInsets.fromLTRB(4, 0, 4, 4),
                  child: Text(title, style: theme.textTheme.titleMedium),
                ),
              ),
              TextButton(
                key: resetKey,
                onPressed: onReset,
                child: Text(context.l10n.resetSection),
              ),
            ],
          ),
          Padding(
            padding: const EdgeInsets.fromLTRB(4, 0, 4, 8),
            child: Text(
              hint,
              style: theme.textTheme.bodySmall?.copyWith(
                color: theme.colorScheme.onSurfaceVariant,
              ),
            ),
          ),
          Card.outlined(
            clipBehavior: Clip.antiAlias,
            child: Padding(padding: const EdgeInsets.all(12), child: child),
          ),
        ],
      ),
    );
  }
}

// ---- Swipes ----

class _SwipePanel extends ConsumerWidget {
  const _SwipePanel();

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final s = ref.watch(swipeActionsProvider);
    final isDefault = s.start == MailAction.auto && s.end == MailAction.auto;
    Widget picker(String key, String label, MailAction value, IconData dir) =>
        Padding(
          padding: const EdgeInsets.symmetric(vertical: 6),
          child: Row(
            children: [
              Icon(dir),
              const SizedBox(width: 12),
              Expanded(child: Text(label)),
              DropdownMenu<MailAction>(
                key: Key('customize.$key'),
                initialSelection: value,
                width: 260,
                leadingIcon: Icon(actionSettingsIcon(value)),
                onSelected: (a) {
                  if (a != null) setActionPref(ref, key, a.id);
                },
                dropdownMenuEntries: [
                  for (final a in swipeActions)
                    DropdownMenuEntry(
                      value: a,
                      label: actionName(l, a),
                      leadingIcon: Icon(actionSettingsIcon(a)),
                    ),
                ],
              ),
            ],
          ),
        );
    return _Panel(
      title: l.swipeActions,
      hint: l.swipeHint,
      resetKey: const Key('customize.swipe.reset'),
      onReset: isDefault
          ? null
          : () {
              setActionPref(ref, 'swipe_start', null);
              setActionPref(ref, 'swipe_end', null);
            },
      child: Column(
        children: [
          picker('swipe_start', l.swipeRight, s.start, Icons.swipe_right),
          picker('swipe_end', l.swipeLeft, s.end, Icons.swipe_left),
        ],
      ),
    );
  }
}

// ---- Row buttons ----

class _HoverPanel extends ConsumerWidget {
  const _HoverPanel();

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final chosen = ref.watch(hoverActionsProvider);
    final full = chosen.length >= maxHoverActions;
    return _Panel(
      title: l.hoverActions,
      hint: l.hoverHint(maxHoverActions),
      resetKey: const Key('customize.hover.reset'),
      onReset: _same(chosen, defaultHoverActions)
          ? null
          : () => setActionPref(ref, 'hover', null),
      child: Wrap(
        spacing: 8,
        runSpacing: 8,
        children: [
          for (final a in hoverableActions)
            FilterChip(
              key: Key('customize.hover.${a.id}'),
              avatar: Icon(actionSettingsIcon(a), size: 18),
              label: Text(
                chosen.contains(a)
                    ? '${chosen.indexOf(a) + 1}. ${actionName(l, a)}'
                    : actionName(l, a),
              ),
              selected: chosen.contains(a),
              showCheckmark: false,
              onSelected: !chosen.contains(a) && full
                  ? null
                  : (on) => setActionPref(ref, 'hover', [
                      for (final x in chosen)
                        if (x != a) x.id,
                      if (on) a.id,
                    ]),
            ),
        ],
      ),
    );
  }
}

// ---- Toolbar ----

class _ToolbarPanel extends ConsumerWidget {
  const _ToolbarPanel();

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final chosen = ref.watch(toolbarActionsProvider);
    final all = [
      ...chosen,
      for (final a in placeableActions)
        if (!chosen.contains(a)) a,
    ];
    void save(List<MailAction> order, Set<MailAction> on) =>
        setActionPref(ref, 'toolbar', [
          for (final a in order)
            if (on.contains(a)) a.id,
        ]);
    return _Panel(
      title: l.toolbarActions,
      hint: l.toolbarHint,
      resetKey: const Key('customize.toolbar.reset'),
      onReset: _same(chosen, defaultToolbarActions)
          ? null
          : () => setActionPref(ref, 'toolbar', null),
      child: _ReorderList<MailAction>(
        keyPrefix: 'customize.toolbar',
        items: all,
        id: (a) => a.id,
        icon: (a) => Icon(actionSettingsIcon(a)),
        label: (a) => actionName(l, a),
        isOn: chosen.contains,
        onToggle: (a, on) => save(
          all,
          {...chosen, if (on) a}..removeWhere((x) => !on && x == a),
        ),
        onReorder: (order) => save(order, chosen.toSet()),
      ),
    );
  }
}

// ---- Address colours ----

/// How the list shows which address mail is for, and each address's colour.
class MarksPanel extends ConsumerWidget {
  const MarksPanel({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final theme = Theme.of(context);
    final style = ref.watch(markStyleProvider);
    final colors = ref.watch(addressColorsProvider);
    final picked = ref.watch(pickedColorsProvider);
    final accounts = ref.watch(accountsProvider).value ?? const <Account>[];
    final isDefault =
        style.length == defaultMarks.length && style.containsAll(defaultMarks);
    return _Panel(
      title: l.marks,
      hint: l.marksHint,
      resetKey: const Key('customize.marks.reset'),
      onReset: isDefault && picked.isEmpty
          ? null
          : () => ref.read(uiPrefsProvider.notifier).set(['marks'], null),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              for (final s in MarkStyle.values)
                FilterChip(
                  key: Key('customize.marks.${s.name}'),
                  label: Text(switch (s) {
                    MarkStyle.bar => l.marksBar,
                    MarkStyle.fade => l.marksFade,
                    MarkStyle.dot => l.marksDot,
                    MarkStyle.shape => l.marksShape,
                  }),
                  selected: style.contains(s),
                  onSelected: (on) => toggleMark(ref, s, on),
                ),
            ],
          ),
          const SizedBox(height: 12),
          for (final a in accounts)
            for (final address in [a.email.toLowerCase(), ...a.aliases])
              Padding(
                padding: const EdgeInsets.only(bottom: 4),
                child: Material(
                  color: theme.colorScheme.surfaceContainerLow,
                  child: AddressMark(
                    color: colors.of(a, address),
                    style: style,
                    child: ListTile(
                      key: Key('customize.mark.$address'),
                      leading: SenderAvatar(
                        address: address,
                        size: 32,
                        badge: style.contains(MarkStyle.dot)
                            ? colors.of(a, address)
                            : null,
                        shape: style.contains(MarkStyle.shape)
                            ? colors.shapeOf(a, address)
                            : null,
                      ),
                      title: Text(address, overflow: TextOverflow.ellipsis),
                      trailing: Icon(
                        Icons.circle,
                        color: colors.of(a, address),
                        semanticLabel: l.marksChange,
                      ),
                      onTap: () async {
                        final c = await showDialog<int>(
                          context: context,
                          builder: (_) => ColorDialog(
                            colors.of(a, address).toARGB32(),
                            title: address,
                            swatches: accountPalette,
                            canReset: true,
                          ),
                        );
                        if (c != null && context.mounted) {
                          setAddressColor(
                            ref,
                            address,
                            c < 0 ? null : Color(c),
                          );
                        }
                      },
                    ),
                  ),
                ),
              ),
        ],
      ),
    );
  }
}

// ---- Navigation ----

class _NavPanel extends ConsumerWidget {
  const _NavPanel();

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final nav = ref.watch(navPrefsProvider);
    final accounts = ref.watch(accountsProvider).value ?? const <Account>[];
    final byId = {for (final a in accounts) a.id: a};
    final boxes = nav.orderLabels(
      [
        for (final m in ref.watch(mailboxesProvider).value ?? const <Mailbox>[])
          if (m.role == 'custom' &&
              m.selectable &&
              byId.containsKey(m.accountId))
            m,
      ]..sort((a, b) {
        final acc = accounts
            .indexWhere((x) => x.id == a.accountId)
            .compareTo(accounts.indexWhere((x) => x.id == b.accountId));
        return acc != 0
            ? acc
            : a.name.toLowerCase().compareTo(b.name.toLowerCase());
      }),
    );
    void hide(String key, bool hidden) => setNavPref(ref, 'hidden', [
      for (final h in nav.hidden)
        if (h != key) h,
      if (hidden) key,
    ]);
    final isDefault =
        nav.hidden.isEmpty &&
        nav.labels.isEmpty &&
        _same(nav.folders, Folder.values);
    return _Panel(
      title: l.navigationList,
      hint: l.navigationHint,
      resetKey: const Key('customize.nav.reset'),
      onReset: isDefault
          ? null
          : () => ref.read(uiPrefsProvider.notifier).set(['nav'], null),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _ReorderList<Folder>(
            keyPrefix: 'customize.folder',
            items: nav.folders,
            id: (f) => f.name,
            icon: (f) => Icon(folderIcon(f)),
            label: (f) => folderLabel(l, f),
            isOn: (f) => !nav.folderHidden(f),
            onToggle: (f, on) => hide(NavPrefs.folderKey(f), !on),
            onReorder: (order) =>
                setNavPref(ref, 'folders', [for (final f in order) f.name]),
          ),
          if (boxes.isNotEmpty) ...[
            const Divider(height: 24),
            Padding(
              padding: const EdgeInsets.fromLTRB(12, 0, 12, 4),
              child: Text(
                l.foldersAndLabels,
                style: Theme.of(context).textTheme.labelLarge,
              ),
            ),
            _ReorderList<Mailbox>(
              keyPrefix: 'customize.label',
              items: boxes,
              id: (m) => m.id,
              icon: (m) => Icon(
                Icons.label_outline,
                color: accounts.length > 1
                    ? ref.watch(addressColorsProvider).of(byId[m.accountId]!)
                    : null,
              ),
              label: (m) => accounts.length > 1
                  ? '${m.name} · ${byId[m.accountId]!.label}'
                  : m.name,
              isOn: (m) => !nav.labelHidden(m.id),
              onToggle: (m, on) => hide(NavPrefs.labelKey(m.id), !on),
              onReorder: (order) =>
                  setNavPref(ref, 'labels', [for (final m in order) m.id]),
            ),
          ],
        ],
      ),
    );
  }
}

/// A short list with drag handles and an on/off switch per entry.
class _ReorderList<T> extends ConsumerWidget {
  const _ReorderList({
    required this.keyPrefix,
    required this.items,
    required this.id,
    required this.icon,
    required this.label,
    required this.isOn,
    required this.onToggle,
    required this.onReorder,
  });

  final String keyPrefix;
  final List<T> items;
  final String Function(T) id;
  final Widget Function(T) icon;
  final String Function(T) label;
  final bool Function(T) isOn;
  final void Function(T, bool) onToggle;
  final void Function(List<T>) onReorder;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final cs = Theme.of(context).colorScheme;
    return ReorderableListView.builder(
      onReorderStart: (_) => Haptics.light(ref),
      onReorderEnd: (_) => Haptics.tick(ref),
      shrinkWrap: true,
      physics: const NeverScrollableScrollPhysics(),
      buildDefaultDragHandles: false,
      itemCount: items.length,
      proxyDecorator: (child, _, a) => Material(
        elevation: 4 * a.value,
        color: cs.surfaceContainerHigh,
        borderRadius: Corners.of(context, 12),
        child: child,
      ),
      onReorderItem: (from, to) {
        final list = [...items];
        list.insert(to, list.removeAt(from));
        onReorder(list);
      },
      itemBuilder: (context, i) {
        final item = items[i];
        final on = isOn(item);
        return ListTile(
          key: Key('$keyPrefix.${id(item)}'),
          contentPadding: const EdgeInsets.only(left: 4, right: 8),
          leading: ReorderableDragStartListener(
            index: i,
            child: Tooltip(
              message: l.dragToReorder,
              child: const MouseRegion(
                cursor: SystemMouseCursors.grab,
                child: Padding(
                  padding: EdgeInsets.all(8),
                  child: Icon(Icons.drag_indicator),
                ),
              ),
            ),
          ),
          title: Row(
            children: [
              IconTheme.merge(
                data: IconThemeData(
                  color: on ? null : cs.onSurfaceVariant.withValues(alpha: 0.5),
                ),
                child: icon(item),
              ),
              const SizedBox(width: 16),
              Expanded(
                child: Text(
                  label(item),
                  overflow: TextOverflow.ellipsis,
                  style: on ? null : TextStyle(color: cs.onSurfaceVariant),
                ),
              ),
            ],
          ),
          trailing: NamedControl(
            name: label(item),
            child: Switch(
              key: Key('$keyPrefix.${id(item)}.switch'),
              value: on,
              onChanged: (v) => onToggle(item, v),
            ),
          ),
        );
      },
    );
  }
}

bool _same<T>(List<T> a, List<T> b) {
  if (a.length != b.length) return false;
  for (var i = 0; i < a.length; i++) {
    if (a[i] != b[i]) return false;
  }
  return true;
}
