import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../accounts/address_picker.dart';
import '../auth/session_controller.dart';
import '../../core/widgets/page_column.dart';

/// The out-of-office reply, null when it was never set up.
final awayProvider = FutureProvider.autoDispose<Away?>(
  (ref) => ref.watch(apiProvider).away(),
);

DateTime _day(DateTime t) => DateTime(t.year, t.month, t.day);

/// The entry in Settings: says so while it is on.
class AwayTile extends ConsumerWidget {
  const AwayTile({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final a = ref.watch(awayProvider).value;
    final day = DateFormat.MMMd(l.localeName);
    final on = a != null && a.enabled && a.ends.isAfter(DateTime.now());
    return ListTile(
      key: const Key('settings.away'),
      leading: Icon(on ? Icons.beach_access : Icons.beach_access_outlined),
      title: Text(l.awayTitle),
      subtitle: Text(
        !on
            ? l.awayHint
            : a.active
            ? l.awayOnUntil(day.format(a.lastDay))
            : l.awayFrom(day.format(a.starts)),
      ),
      trailing: const Icon(Icons.chevron_right),
      onTap: () => Navigator.of(context)
          .push(MaterialPageRoute<void>(builder: (_) => const AwayScreen())),
    );
  }
}

/// Settings › Out of office.
class AwayScreen extends ConsumerWidget {
  const AwayScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final away = ref.watch(awayProvider);
    final accounts = ref.watch(accountsProvider);
    Widget page(Widget body) => Scaffold(
      appBar: AppBar(title: Text(l.awayTitle)),
      body: Center(child: body),
    );
    final e = away.error ?? accounts.error;
    if (e != null) return page(Text(describeError(l, e)));
    if (!away.hasValue || !accounts.hasValue) {
      return page(const CircularProgressIndicator());
    }
    return _Form(was: away.value, accounts: accounts.value!);
  }
}

class _Form extends ConsumerStatefulWidget {
  const _Form({required this.was, required this.accounts});

  final Away? was;
  final List<Account> accounts;

  @override
  ConsumerState<_Form> createState() => _FormState();
}

class _FormState extends ConsumerState<_Form> {
  late bool _on = widget.was?.enabled ?? false;
  late bool _knownOnly = widget.was?.knownOnly ?? false;
  late DateTime _first;
  late DateTime _last;
  late Set<String> _accounts;
  late Set<GroupAddress> _addresses;
  final _subject = TextEditingController();
  late final _text = TextEditingController(text: widget.was?.text);
  var _filled = false;
  var _busy = false;

  @override
  void initState() {
    super.initState();
    final was = widget.was;
    final today = _day(DateTime.now());
    // Dates that are over are no use for the next time.
    if (was != null && was.ends.isAfter(DateTime.now())) {
      _first = _day(was.starts);
      _last = was.lastDay;
    } else {
      _on = false;
      _first = today;
      _last = DateTime(today.year, today.month, today.day + 7);
    }
    final all = {for (final a in widget.accounts) a.id};
    _accounts = was == null ? all : was.accounts.toSet().intersection(all);
    _addresses = {
      for (final a in widget.accounts)
        ...addressesOf(a).where((x) => was?.addresses.contains(x) ?? false),
    };
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_filled) return;
    _filled = true;
    final s = widget.was?.subject ?? '';
    _subject.text = s.isEmpty ? context.l10n.awayTitle : s;
  }

  @override
  void dispose() {
    _subject.dispose();
    _text.dispose();
    super.dispose();
  }

  Future<void> _pick({required bool first}) async {
    final today = _day(DateTime.now());
    final from = first && _first.isBefore(today) ? _first : today;
    final d = await showDatePicker(
      context: context,
      initialDate: first ? _first : _last,
      firstDate: first ? from : (_first.isAfter(today) ? _first : today),
      lastDate: DateTime(today.year + 1, today.month, today.day),
    );
    if (d == null || !mounted) return;
    setState(() {
      if (first) {
        _first = d;
        if (_last.isBefore(d)) _last = d;
      } else {
        _last = d;
      }
    });
  }

  bool get _complete =>
      !_on ||
      (_subject.text.trim().isNotEmpty &&
          _text.text.trim().isNotEmpty &&
          (_accounts.isNotEmpty || _addresses.isNotEmpty));

  Future<void> _save() async {
    final l = context.l10n;
    final toasts = context.toasts;
    final nav = Navigator.of(context);
    setState(() => _busy = true);
    try {
      await ref
          .read(apiProvider)
          .setAway(
            Away(
              enabled: _on,
              starts: _first,
              ends: DateTime(_last.year, _last.month, _last.day + 1),
              subject: _subject.text.trim(),
              text: _text.text.trim(),
              accounts: _accounts.toList(),
              addresses: _addresses.toList(),
              knownOnly: _knownOnly,
            ),
          );
      ref.invalidate(awayProvider);
      toasts.show(_on ? l.awaySavedOn : l.awaySavedOff);
      nav.pop();
    } on ApiException catch (e) {
      toasts.error(describeError(l, e));
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final day = DateFormat.yMMMEd(l.localeName);
    final was = widget.was;
    return ListenableBuilder(
      listenable: Listenable.merge([_subject, _text]),
      builder: (context, _) => Scaffold(
        appBar: AppBar(
          title: Text(l.awayTitle),
          actions: [
            Padding(
              padding: const EdgeInsets.only(right: 12),
              child: FilledButton(
                key: const Key('away.save'),
                onPressed: _busy || !_complete ? null : _save,
                child: Text(l.save),
              ),
            ),
          ],
        ),
        body: PageColumn(
          maxWidth: 640,
          child: ListView(
            padding: const EdgeInsets.symmetric(vertical: 8),
            children: [
              SwitchListTile(
                key: const Key('away.on'),
                title: Text(l.awaySwitch),
                subtitle: Text(l.awayIntro),
                value: _on,
                onChanged: (v) => setState(() => _on = v),
              ),
              ListTile(
                key: const Key('away.first'),
                leading: const Icon(Icons.event_outlined),
                title: Text(l.awayFirstDay),
                subtitle: Text(day.format(_first)),
                onTap: () => _pick(first: true),
              ),
              ListTile(
                key: const Key('away.last'),
                leading: const Icon(Icons.event_available_outlined),
                title: Text(l.awayLastDay),
                subtitle: Text(day.format(_last)),
                onTap: () => _pick(first: false),
              ),
              Padding(
                padding: const EdgeInsets.fromLTRB(16, 12, 16, 0),
                child: TextField(
                  key: const Key('away.subject'),
                  controller: _subject,
                  maxLength: 150,
                  textCapitalization: TextCapitalization.sentences,
                  decoration: InputDecoration(
                    labelText: l.subjectLabel,
                    helperText: l.awaySubjectHelp,
                    helperMaxLines: 2,
                    counterText: '',
                  ),
                ),
              ),
              Padding(
                padding: const EdgeInsets.fromLTRB(16, 16, 16, 8),
                child: TextField(
                  key: const Key('away.text'),
                  controller: _text,
                  minLines: 5,
                  maxLines: null,
                  maxLength: 8000,
                  buildCounter: (
                    _, {
                    required currentLength,
                    required isFocused,
                    maxLength,
                  }) => null,
                  keyboardType: TextInputType.multiline,
                  textCapitalization: TextCapitalization.sentences,
                  decoration: InputDecoration(
                    labelText: l.awayText,
                    hintText: l.awayTextHint,
                    alignLabelWithHint: true,
                  ),
                ),
              ),
              SwitchListTile(
                key: const Key('away.known'),
                title: Text(l.awayKnownOnly),
                subtitle: Text(l.awayKnownOnlyHint),
                value: _knownOnly,
                onChanged: (v) => setState(() => _knownOnly = v),
              ),
              if (widget.accounts.length > 1 ||
                  (ref.watch(singleAddressesProvider) &&
                      widget.accounts.any((a) => a.aliases.isNotEmpty))) ...[
                Padding(
                  padding: const EdgeInsets.fromLTRB(16, 12, 16, 4),
                  child: Text(
                    l.awayAccounts,
                    style: t.textTheme.titleSmall?.copyWith(
                      color: t.colorScheme.primary,
                    ),
                  ),
                ),
                Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 16),
                  child: AddressPicker(
                    name: 'away',
                    single: ref.watch(singleAddressesProvider),
                    // Mail that names no address is not answered.
                    mainHint: false,
                    picked: (accounts: _accounts, addresses: _addresses),
                    onChanged: (p) => setState(() {
                      _accounts = p.accounts;
                      _addresses = p.addresses;
                    }),
                  ),
                ),
              ],
              if (was != null && was.answered > 0)
                ExpansionTile(
                  key: const Key('away.answered'),
                  shape: const Border(),
                  leading: const Icon(Icons.mark_email_read_outlined),
                  title: Text(l.awayAnswered(was.answered)),
                  children: [
                    for (final who in was.answeredWho)
                      ListTile(dense: true, title: Text(who)),
                  ],
                ),
            ],
          ),
        ),
      ),
    );
  }
}
