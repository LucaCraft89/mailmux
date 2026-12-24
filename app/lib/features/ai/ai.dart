import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/prefs/ui_prefs.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../theme/theme_settings.dart';

const _hiddenPath = ['ai', 'hidden'];

/// What mail goes to the model for; each is agreed to by itself.
enum AiUse {
  conversation(['ai', 'agreed']),
  digest(['ai', 'agreedDigest']),
  ask(['ai', 'agreedAsk']),
  chat(['ai', 'agreedChat']);

  const AiUse(this.path);
  final List<String> path;
}

/// The language model the server offers, if any.
final aiStatusProvider = FutureProvider<AiStatus?>((ref) async {
  try {
    final s = await ref.watch(apiProvider).aiStatus();
    return s.model.isEmpty ? null : s;
  } on NotFoundException {
    return null; // A server that predates it.
  }
});

final aiHiddenProvider = Provider<bool>(
  (ref) => ref.watch(uiPrefsProvider).at(_hiddenPath) == true,
);

/// Null when there is no model or the user does not want to see it.
final aiProvider = Provider<AiStatus?>(
  (ref) =>
      ref.watch(aiHiddenProvider) ? null : ref.watch(aiStatusProvider).value,
);

void hideAi(WidgetRef ref, bool hide) =>
    ref.read(uiPrefsProvider.notifier).set(_hiddenPath, hide ? true : null);

String describeAiError(AppLocalizations l, Object e) => switch (e) {
  AiException(:final code) => switch (code) {
    'ai_unreachable' => l.aiUnreachable,
    'ai_slow' => l.aiSlow,
    'ai_key' => l.aiKeyRefused,
    'ai_model' => l.aiModelUnknown,
    'ai_address' => l.aiAddressBad,
    'ai_busy' => l.aiBusy,
    'ai_nothing' => l.aiNothing,
    'ai_broke_off' => l.aiBrokeOff,
    'ai_no_tools' => l.aiNoTools,
    'ai_private' => l.aiPrivateRefused,
    _ => l.aiRefused,
  },
  RateLimitedException() => l.aiTooMany,
  ApiException() => describeError(l, e),
  _ => l.aiBrokeOff,
};

/// Before mail goes to a company for the first time, the user says yes.
Future<bool> mayAskAi(
  BuildContext context,
  WidgetRef ref,
  AiStatus ai, {
  AiUse use = AiUse.conversation,
}) async {
  final path = use.path;
  if (ai.own || ref.read(uiPrefsProvider).at(path) == ai.host) {
    return true;
  }
  final prefs = ref.read(uiPrefsProvider.notifier);
  final yes = await showDialog<bool>(
    context: context,
    builder: (context) {
      final l = context.l10n;
      return AlertDialog(
        title: Text(l.aiConsentTitle(ai.host)),
        content: SingleChildScrollView(
          child: Text(switch (use) {
            AiUse.conversation => l.aiConsentBody(ai.host),
            AiUse.digest => l.digestConsentBody(ai.host),
            AiUse.ask => l.askConsentBody(ai.host),
            AiUse.chat => l.chatConsentBody(ai.host),
          }),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: Text(l.cancel),
          ),
          FilledButton(
            key: const Key('ai.agree'),
            onPressed: () => Navigator.pop(context, true),
            child: Text(l.aiConsentYes),
          ),
        ],
      );
    },
  );
  if (yes == true) unawaited(prefs.set(path, ai.host));
  return yes == true;
}

/// Collects an answer as it is written, for the widget that shows it.
class AiAnswer extends ChangeNotifier {
  String _text = '';

  /// Models add bold marks also when told not to.
  String get text => _text.replaceAll('**', '');
  set text(String s) => _text = s;
  Object? error;
  StreamSubscription<String>? _sub;

  bool get busy => _sub != null;
  bool get complete => !busy && error == null && text.isNotEmpty;

  void start(Stream<String> parts) {
    stop();
    text = '';
    error = null;
    _sub = parts.listen(
      (s) {
        _text += s;
        notifyListeners();
      },
      onError: (Object e) {
        error = e;
        _sub = null;
        notifyListeners();
      },
      onDone: () {
        _sub = null;
        text = text.trimRight();
        notifyListeners();
      },
      cancelOnError: true,
    );
    notifyListeners();
  }

  void stop() {
    unawaited(_sub?.cancel());
    _sub = null;
  }

  @override
  void dispose() {
    stop();
    super.dispose();
  }
}

String _lang(BuildContext context) =>
    Localizations.localeOf(context).languageCode;

/// Summaries of this session, by conversation and newest message.
final _summariesProvider = Provider<Map<String, String>>((ref) {
  ref.watch(apiProvider);
  return {};
});

/// "Summarise" above a conversation, then the summary in its place.
class SummaryCard extends ConsumerStatefulWidget {
  SummaryCard({required this.threadId, required String newest})
    : id = '$threadId/$newest',
      super(key: ValueKey('ai.summary/$threadId/$newest'));
  final String threadId;

  /// Changes when a message arrives: the summary would be out of date.
  final String id;

  @override
  ConsumerState<SummaryCard> createState() => _SummaryCardState();
}

class _SummaryCardState extends ConsumerState<SummaryCard> {
  final _answer = AiAnswer();

  @override
  void initState() {
    super.initState();
    _answer.text = ref.read(_summariesProvider)[widget.id] ?? '';
  }

  @override
  void dispose() {
    _answer.dispose();
    super.dispose();
  }

  Future<void> _start(AiStatus ai) async {
    if (!await mayAskAi(context, ref, ai) || !mounted) return;
    final all = ref.read(_summariesProvider);
    final parts = ref
        .read(apiProvider)
        .aiSummary(widget.threadId, _lang(context));
    late final VoidCallback keep;
    keep = () {
      if (_answer.complete) all[widget.id] = _answer.text;
      if (!_answer.busy) _answer.removeListener(keep);
    };
    _answer.start(parts);
    _answer.addListener(keep);
  }

  @override
  Widget build(BuildContext context) {
    final ai = ref.watch(aiProvider);
    if (ai == null) return const SizedBox.shrink();
    final l = context.l10n;
    final t = Theme.of(context);
    return ListenableBuilder(
      listenable: _answer,
      builder: (context, _) {
        final a = _answer;
        if (!a.busy && a.text.isEmpty && a.error == null) {
          return Align(
            alignment: AlignmentDirectional.centerStart,
            child: Padding(
              padding: const EdgeInsets.fromLTRB(4, 0, 4, 8),
              child: OutlinedButton.icon(
                key: const Key('ai.summarise'),
                icon: const Icon(Icons.auto_awesome_outlined),
                label: Text(l.aiSummarise),
                onPressed: () => _start(ai),
              ),
            ),
          );
        }
        return Card.filled(
          key: const Key('ai.summary'),
          margin: const EdgeInsets.fromLTRB(4, 0, 4, 12),
          color: t.colorScheme.secondaryContainer,
          shape: RoundedRectangleBorder(borderRadius: Corners.of(context, 16)),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(16, 12, 16, 12),
            child: DefaultTextStyle.merge(
              style: TextStyle(color: t.colorScheme.onSecondaryContainer),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                spacing: 8,
                children: [
                  Row(
                    spacing: 8,
                    children: [
                      Icon(
                        Icons.auto_awesome_outlined,
                        size: 18,
                        color: t.colorScheme.onSecondaryContainer,
                      ),
                      Expanded(
                        child: Text(
                          l.aiSummary,
                          style: t.textTheme.titleSmall?.copyWith(
                            color: t.colorScheme.onSecondaryContainer,
                          ),
                        ),
                      ),
                    ],
                  ),
                  if (a.text.isNotEmpty) SelectableText(a.text),
                  if (a.busy) const LinearProgressIndicator(),
                  if (a.busy && a.text.isEmpty) Text(l.aiReading),
                  if (!a.busy && bringsItsOwn(a.text, ''))
                    Text(
                      l.aiRisky,
                      key: const Key('ai.risky'),
                      style: const TextStyle(fontWeight: FontWeight.w600),
                    ),
                  if (a.error case final e?) ...[
                    Text(describeAiError(l, e), key: const Key('ai.error')),
                    Align(
                      alignment: AlignmentDirectional.centerEnd,
                      child: TextButton(
                        onPressed: () => _start(ai),
                        child: Text(l.retry),
                      ),
                    ),
                  ],
                  AiSource(ai, color: t.colorScheme.onSecondaryContainer),
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}

/// Who wrote it, and that it can be wrong.
class AiSource extends StatelessWidget {
  const AiSource(this.ai, {super.key, this.color});
  final AiStatus ai;
  final Color? color;

  @override
  Widget build(BuildContext context) => Text(
    ai.own
        ? context.l10n.aiSourceOwn(ai.model)
        : context.l10n.aiSource(ai.model, ai.host),
    style: Theme.of(context).textTheme.bodySmall?.copyWith(color: color),
  );
}

final _risky = RegExp(
  r'https?://\S+|www\.\S+|[^\s<>@]+@[^\s<>@]+\.\w+' // links, addresses
  r'|\bIBAN\b|\b[A-Z]{2}\d{2}(?: ?[A-Z0-9]{2,4}){2,}\b'
  r'|\d(?:[ -]?\d){8,}', // account, card and phone numbers
);

/// Does the text hold a link, an address or an account number that the user
/// did not give? Mail can talk a model into adding one.
bool bringsItsOwn(String draft, String ask) =>
    _risky.allMatches(draft).any((m) => !ask.contains(m[0]!));

/// Has a message drafted: an answer to [messageId], or a new one. Gives the
/// text the user took, null if none.
Future<String?> draftWithAi(
  BuildContext context,
  WidgetRef ref, {
  String? messageId,
}) async {
  final ai = ref.read(aiProvider);
  if (ai == null || !await mayAskAi(context, ref, ai)) return null;
  if (!context.mounted) return null;
  return showDialog<String>(
    context: context,
    builder: (_) => _DraftDialog(ai: ai, messageId: messageId),
  );
}

class _DraftDialog extends ConsumerStatefulWidget {
  const _DraftDialog({required this.ai, this.messageId});
  final AiStatus ai;
  final String? messageId;

  @override
  ConsumerState<_DraftDialog> createState() => _DraftDialogState();
}

class _DraftDialogState extends ConsumerState<_DraftDialog> {
  final _ask = TextEditingController();
  final _text = TextEditingController();
  final _answer = AiAnswer();

  @override
  void initState() {
    super.initState();
    _answer.addListener(() => _text.text = _answer.text);
  }

  @override
  void dispose() {
    _answer.dispose();
    _ask.dispose();
    _text.dispose();
    super.dispose();
  }

  void _write() => _answer.start(
    ref
        .read(apiProvider)
        .aiDraft(
          messageId: widget.messageId,
          ask: _ask.text.trim(),
          lang: _lang(context),
        ),
  );

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final reply = widget.messageId != null;
    return ListenableBuilder(
      listenable: Listenable.merge([_answer, _ask, _text]),
      builder: (context, _) {
        final a = _answer;
        final again = a.text.isNotEmpty && !a.busy;
        final canWrite = !a.busy && _ask.text.trim().isNotEmpty;
        final write = again
            ? OutlinedButton(
                key: const Key('ai.write'),
                onPressed: canWrite ? _write : null,
                child: Text(l.aiWriteAgain),
              )
            : FilledButton(
                key: const Key('ai.write'),
                onPressed: canWrite ? _write : null,
                child: Text(l.aiWrite),
              );
        return AlertDialog(
          title: Text(l.aiDraft),
          scrollable: true,
          content: SizedBox(
            width: 560,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              spacing: 12,
              children: [
                TextField(
                  key: const Key('ai.ask'),
                  controller: _ask,
                  autofocus: true,
                  minLines: 1,
                  maxLines: 4,
                  maxLength: 2000,
                  decoration: InputDecoration(
                    labelText: l.aiAsk,
                    hintText: reply ? l.aiAskReplyHint : l.aiAskNewHint,
                    counterText: '',
                  ),
                ),
                Align(
                  alignment: AlignmentDirectional.centerStart,
                  child: write,
                ),
                if (a.busy) const LinearProgressIndicator(),
                if (a.busy && a.text.isEmpty) Text(l.aiReading),
                if (a.text.isNotEmpty)
                  TextField(
                    key: const Key('ai.text'),
                    controller: _text,
                    readOnly: a.busy,
                    minLines: 4,
                    maxLines: 14,
                    decoration: InputDecoration(labelText: l.aiDraftText),
                  ),
                if (!a.busy && bringsItsOwn(_text.text, _ask.text))
                  Text(
                    l.aiRisky,
                    key: const Key('ai.risky'),
                    style: TextStyle(
                      color: Theme.of(context).colorScheme.error,
                    ),
                  ),
                if (a.error case final e?)
                  Text(
                    describeAiError(l, e),
                    key: const Key('ai.error'),
                    style: TextStyle(
                      color: Theme.of(context).colorScheme.error,
                    ),
                  ),
                AiSource(widget.ai),
              ],
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(context),
              child: Text(l.cancel),
            ),
            if (again)
              FilledButton(
                key: const Key('ai.insert'),
                onPressed: _text.text.trim().isEmpty
                    ? null
                    : () => Navigator.pop(context, _text.text.trim()),
                child: Text(l.aiInsert),
              ),
          ],
        );
      },
    );
  }
}

final adminAiProvider = FutureProvider.autoDispose<AiAdminConfig>(
  (ref) => ref.watch(apiProvider).adminAi(),
);

/// Admin settings of the language model.
class AiTab extends ConsumerStatefulWidget {
  const AiTab({super.key});

  @override
  ConsumerState<AiTab> createState() => _AiTabState();
}

class _AiTabState extends ConsumerState<AiTab> {
  final _url = TextEditingController();
  final _model = TextEditingController();
  final _key = TextEditingController();
  bool _loaded = false;
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    for (final c in [_url, _model, _key]) {
      c.dispose();
    }
    super.dispose();
  }

  Future<void> _run(Future<void> Function() change, String done) async {
    final l = context.l10n;
    final toasts = context.toasts;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await change();
      _key.clear();
      _loaded = false;
      ref.invalidate(adminAiProvider);
      ref.invalidate(aiStatusProvider);
      toasts.show(done);
    } on ApiException catch (e) {
      final shown = e is BadRequestException && e.message.startsWith('ai_')
          ? AiException(e.message)
          : e;
      if (mounted) setState(() => _error = describeAiError(l, shown));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    return ref
        .watch(adminAiProvider)
        .when(
          loading: () => const Center(child: LoadingIndicator()),
          error: (e, _) => Center(
            child: Text(
              e is NotFoundException
                  ? l.featureNotOnServer
                  : describeError(l, e),
              textAlign: TextAlign.center,
            ),
          ),
          data: (cfg) {
            if (!_loaded) {
              _loaded = true;
              _url.text = cfg.url;
              _model.text = cfg.model;
            }
            final api = ref.read(apiProvider);
            return Center(
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 720),
                child: ListView(
                  padding: const EdgeInsets.all(16),
                  children: [
                    Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      spacing: 12,
                      children: [
                        Text(l.aiAdminIntro),
                        TextField(
                          key: const Key('admin.ai.url'),
                          controller: _url,
                          keyboardType: TextInputType.url,
                          decoration: InputDecoration(
                            labelText: l.aiAddress,
                            hintText: 'http://ollama:11434',
                            helperText: l.aiAddressHelp,
                            helperMaxLines: 4,
                          ),
                        ),
                        TextField(
                          key: const Key('admin.ai.model'),
                          controller: _model,
                          autocorrect: false,
                          decoration: InputDecoration(
                            labelText: l.aiModel,
                            hintText: 'gemma3:4b',
                            helperText: l.aiModelHelp,
                            helperMaxLines: 3,
                          ),
                        ),
                        TextField(
                          key: const Key('admin.ai.key'),
                          controller: _key,
                          obscureText: true,
                          decoration: InputDecoration(
                            labelText: l.aiKey,
                            helperText: cfg.hasKey ? l.aiKeyKeep : l.aiKeyHelp,
                            helperMaxLines: 2,
                          ),
                        ),
                        if (_busy) const LinearProgressIndicator(),
                        if (_error case final e?)
                          Text(
                            e,
                            key: const Key('admin.ai.error'),
                            style: TextStyle(
                              color: Theme.of(context).colorScheme.error,
                            ),
                          ),
                        Row(
                          mainAxisAlignment: MainAxisAlignment.end,
                          spacing: 8,
                          children: [
                            if (cfg.configured)
                              TextButton(
                                key: const Key('admin.ai.off'),
                                onPressed: _busy
                                    ? null
                                    : () =>
                                          _run(api.adminRemoveAi, l.aiOffDone),
                                child: Text(l.aiOff),
                              ),
                            FilledButton(
                              key: const Key('admin.ai.save'),
                              onPressed: _busy
                                  ? null
                                  : () => _run(
                                      () => api.adminSetAi(
                                        url: _url.text.trim(),
                                        model: _model.text.trim(),
                                        key: _key.text.trim(),
                                      ),
                                      l.saved,
                                    ),
                              child: Text(l.save),
                            ),
                          ],
                        ),
                      ],
                    ),
                  ],
                ),
              ),
            );
          },
        );
  }
}
