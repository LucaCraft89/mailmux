import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import 'ai.dart';
import 'digest.dart';

/// A question about the mail, and what each message found says about it.
class AskScreen extends ConsumerStatefulWidget {
  const AskScreen({super.key, this.question = ''});

  /// Asked at once when there is one.
  final String question;

  @override
  ConsumerState<AskScreen> createState() => _AskScreenState();
}

class _AskScreenState extends ConsumerState<AskScreen> {
  late final _question = TextEditingController(text: widget.question);
  final _answer = AiAnswer();
  List<AskSource>? _sources;
  final _notes = <({int n, String text})>[];

  @override
  void initState() {
    super.initState();
    _answer.addListener(() {
      if (mounted) {
        onAiError(_answer.error, () => ref.invalidate(aiStatusProvider));
      }
    });
    if (widget.question.isNotEmpty) {
      WidgetsBinding.instance.addPostFrameCallback((_) => _ask());
    }
  }

  @override
  void dispose() {
    _answer.dispose();
    _question.dispose();
    super.dispose();
  }

  Future<void> _ask() async {
    final ai = ref.read(aiProvider);
    final q = _question.text.trim();
    if (ai == null || q.isEmpty || _answer.busy) return;
    if (!await mayAskAi(context, ref, ai, use: AiUse.ask) || !mounted) return;
    FocusScope.of(context).unfocus();
    setState(() {
      _sources = null;
      _notes.clear();
    });
    _answer.start(
      ref
          .read(apiProvider)
          .aiAsk(
            question: q,
            lang: Localizations.localeOf(context).languageCode,
            host: ai.host,
            onSources: (s) {
              if (mounted) setState(() => _sources = s);
            },
            onNote: (n, text) {
              if (mounted) setState(() => _notes.add((n: n, text: text)));
            },
          ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final ai = ref.watch(aiProvider);
    return Scaffold(
      appBar: AppBar(title: Text(l.askTitle)),
      body: ai == null
          ? Center(child: Text(l.featureNotOnServer))
          : Center(
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 720),
                child: ListenableBuilder(
                  listenable: Listenable.merge([_answer, _question]),
                  builder: (context, _) => ListView(
                    padding: const EdgeInsets.all(16),
                    children: [
                      TextField(
                        key: const Key('ask.question'),
                        controller: _question,
                        autofocus: widget.question.isEmpty,
                        maxLength: 500,
                        minLines: 1,
                        maxLines: 4,
                        textInputAction: TextInputAction.search,
                        onSubmitted: (_) => _ask(),
                        decoration: InputDecoration(
                          labelText: l.askQuestion,
                          hintText: l.askHint,
                          counterText: '',
                          suffixIcon: IconButton(
                            key: const Key('ask.go'),
                            tooltip: l.askGo,
                            icon: const Icon(Icons.arrow_upward),
                            onPressed:
                                _answer.busy || _question.text.trim().isEmpty
                                ? null
                                : _ask,
                          ),
                        ),
                      ),
                      const SizedBox(height: 16),
                      ..._result(context, ai),
                    ],
                  ),
                ),
              ),
            ),
    );
  }

  List<Widget> _result(BuildContext context, AiStatus ai) {
    final l = context.l10n;
    final t = Theme.of(context);
    final locale = Localizations.localeOf(context).toLanguageTag();
    final a = _answer;
    final sources = _sources;
    if (!a.busy && a.error == null && sources == null) return const [];
    if (!a.busy && a.error == null && sources!.isEmpty) {
      return [Text(l.askNothing, key: const Key('ask.nothing'))];
    }
    final byNumber = {for (final x in sources ?? const <AskSource>[]) x.n: x};
    final noted = {for (final x in _notes) x.n};
    final others = [
      for (final x in byNumber.values)
        if (!noted.contains(x.n)) x,
    ];
    MailSourceTile tile(AskSource x) => MailSourceTile(
      x.mail,
      date: formatRelativeDate(x.date, locale: locale),
    );
    return [
      for (final x in _notes)
        if (byNumber[x.n] case final from?)
          NoteCard(
            key: Key('ask.note.${x.n}'),
            text: x.text,
            warn: bringsItsOwn(x.text, _question.text),
            sources: [tile(from)],
          ),
      if (a.busy)
        Padding(
          padding: const EdgeInsets.symmetric(vertical: 8),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: 8,
            children: [
              const LinearProgressIndicator(),
              Text(
                sources == null ? l.askSearching : l.askReading(sources.length),
              ),
            ],
          ),
        )
      else if (a.error case final e?)
        Text(
          describeAiError(l, e),
          key: const Key('ai.error'),
          style: TextStyle(color: t.colorScheme.error),
        )
      else if (_notes.isEmpty)
        Text(l.askUnanswered, key: const Key('ask.unanswered')),
      if (_notes.isNotEmpty)
        Padding(padding: const EdgeInsets.all(4), child: AiSource(ai)),
      if (!a.busy && others.isNotEmpty) ...[
        Padding(
          padding: const EdgeInsets.fromLTRB(4, 12, 4, 8),
          child: Text(l.askOthers, style: t.textTheme.titleSmall),
        ),
        Card.outlined(
          key: const Key('ask.others'),
          clipBehavior: Clip.antiAlias,
          child: Column(children: others.map(tile).toList()),
        ),
      ],
    ];
  }
}
