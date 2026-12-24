import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../compose/compose_draft.dart';
import '../compose/compose_screen.dart';
import '../compose/outgoing.dart';
import '../mail/mail_controllers.dart';
import '../theme/theme_settings.dart';
import 'ai.dart';
import 'digest.dart';

sealed class ChatItem {}

class ChatText extends ChatItem {
  ChatText(this.text, {required this.mine});
  String text;
  final bool mine;
}

/// What the assistant looked up.
class ChatUsed extends ChatItem {
  ChatUsed(this.use);
  final ChatLookup use;
}

enum ProposalState { open, working, done, undone }

class ChatProposal extends ChatItem {
  ChatProposal(this.what);
  final Proposal what;
  ProposalState state = ProposalState.open;
}

/// The conversation with the assistant. It lives only here, until the app
/// closes, the user signs out or starts a new one.
class ChatController extends ChangeNotifier {
  ChatController(this._ref);
  final Ref _ref;
  final items = <ChatItem>[];

  /// What the server wants back with the next message.
  List<dynamic> _history = const [];
  StreamSubscription<String>? _sub;
  Object? error;
  String _last = '';
  int _from = 0;

  bool get busy => _sub != null;

  /// All the user wrote: links in there are their own.
  String get mine => items
      .whereType<ChatText>()
      .where((t) => t.mine)
      .map((t) => t.text)
      .join('\n');

  /// [host]: where the user agreed to send mail to.
  void send(String text, String host) {
    if (busy) return;
    error = null;
    _last = text;
    _from = items.length;
    items.add(ChatText(text, mine: true));
    _sub = _ref
        .read(apiProvider)
        .aiChat(
          message: text,
          history: _history,
          host: host,
          onHistory: (h) => _history = h,
          onUsed: (u) => _add(ChatUsed(u)),
          onProposal: (p) => _add(ChatProposal(p)),
        )
        .listen(
          (s) {
            final last = items.last;
            if (last is ChatText && !last.mine) {
              last.text += s;
            } else {
              items.add(ChatText(s, mine: false));
            }
            notifyListeners();
          },
          onError: (Object e) {
            error = e;
            onAiError(e, () => _ref.invalidate(aiStatusProvider));
            _sub = null;
            notifyListeners();
          },
          onDone: () {
            _sub = null;
            notifyListeners();
          },
        );
    notifyListeners();
  }

  void _add(ChatItem i) {
    items.add(i);
    notifyListeners();
  }

  /// Asks the last question again. Confirmed proposals stay in sight.
  void retry(String host) {
    final kept = [
      for (final i in items.skip(_from))
        if (i is ChatProposal && i.state != ProposalState.open) i,
    ];
    items
      ..removeRange(_from, items.length)
      ..addAll(kept);
    send(_last, host);
  }

  void stop() {
    unawaited(_sub?.cancel());
    _sub = null;
    notifyListeners();
  }

  void clear() {
    items.clear();
    _history = const [];
    error = null;
    stop();
  }

  void changed() => notifyListeners();

  @override
  void dispose() {
    unawaited(_sub?.cancel());
    super.dispose();
  }
}

final chatProvider = Provider<ChatController>((ref) {
  // Another user or server: another conversation.
  ref.watch(sessionProvider.select((s) => (s.server, s.token)));
  final c = ChatController(ref);
  ref.onDispose(c.dispose);
  return c;
});

/// A conversation with an assistant that can look things up in the mail.
class ChatScreen extends ConsumerStatefulWidget {
  const ChatScreen({super.key});

  @override
  ConsumerState<ChatScreen> createState() => _ChatScreenState();
}

class _ChatScreenState extends ConsumerState<ChatScreen> {
  final _text = TextEditingController();

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  Future<void> _send(String text) async {
    final ai = ref.read(aiWriterProvider);
    final chat = ref.read(chatProvider);
    if (ai == null || text.trim().isEmpty || chat.busy) return;
    if (!await mayAskAi(context, ref, ai, use: AiUse.chat) || !mounted) return;
    _text.clear();
    chat.send(text.trim(), ai.host);
  }

  Future<void> _retry() async {
    final ai = ref.read(aiWriterProvider);
    final chat = ref.read(chatProvider);
    if (ai == null || chat.busy) return;
    if (!await mayAskAi(context, ref, ai, use: AiUse.chat) || !mounted) return;
    chat.retry(ai.host);
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final ai = ref.watch(aiWriterProvider);
    final chat = ref.watch(chatProvider);
    return ListenableBuilder(
      listenable: chat,
      builder: (context, _) => Scaffold(
        appBar: AppBar(
          title: Text(l.chatTitle),
          actions: [
            if (chat.items.isNotEmpty)
              IconButton(
                key: const Key('chat.new'),
                tooltip: l.chatNew,
                icon: const Icon(Icons.restart_alt),
                onPressed: chat.clear,
              ),
          ],
        ),
        body: ai == null
            ? Center(child: Text(l.featureNotOnServer))
            : SafeArea(
                child: Center(
                  child: ConstrainedBox(
                    constraints: const BoxConstraints(maxWidth: 720),
                    child: Column(
                      children: [
                        Expanded(
                          child: chat.items.isEmpty
                              ? _empty(context)
                              : _items(context, chat),
                        ),
                        _input(context, chat),
                        Padding(
                          padding: const EdgeInsets.fromLTRB(16, 0, 16, 8),
                          child: AiSource(ai),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
      ),
    );
  }

  Widget _empty(BuildContext context) {
    final l = context.l10n;
    return Center(
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(24),
        child: Column(
          spacing: 12,
          children: [
            Icon(
              Icons.auto_awesome_outlined,
              size: 40,
              color: Theme.of(context).colorScheme.primary,
            ),
            Text(l.chatIntro, textAlign: TextAlign.center),
            for (final s in [l.chatTry1, l.chatTry2, l.chatTry3])
              ActionChip(label: Text(s), onPressed: () => _send(s)),
          ],
        ),
      ),
    );
  }

  /// Newest at the bottom, and it stays in view as it grows.
  Widget _items(BuildContext context, ChatController chat) {
    final l = context.l10n;
    final t = Theme.of(context);
    final tail = <Widget>[
      if (chat.busy)
        const Padding(
          padding: EdgeInsets.symmetric(vertical: 12),
          child: LinearProgressIndicator(),
        ),
      if (chat.error case final e?)
        Row(
          key: const Key('chat.error'),
          children: [
            Expanded(
              child: Text(
                describeAiError(l, e),
                style: TextStyle(color: t.colorScheme.error),
              ),
            ),
            TextButton(onPressed: _retry, child: Text(l.retry)),
          ],
        ),
    ];
    final n = chat.items.length;
    return ListView.builder(
      reverse: true,
      padding: const EdgeInsets.all(16),
      itemCount: n + 1,
      itemBuilder: (context, i) => i == 0
          ? Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: tail,
            )
          : switch (chat.items[n - i]) {
              final ChatText x => _Bubble(x, warn: _risky(chat, x)),
              ChatUsed(:final use) => _Used(use),
              final ChatProposal p => _ProposalCard(p, chat),
            },
    );
  }

  bool _risky(ChatController chat, ChatText x) =>
      !x.mine && bringsItsOwn(x.text, chat.mine);

  Widget _input(BuildContext context, ChatController chat) {
    final l = context.l10n;
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 8, 16, 8),
      child: TextField(
        key: const Key('chat.text'),
        controller: _text,
        minLines: 1,
        maxLines: 5,
        maxLength: 4000,
        textInputAction: TextInputAction.send,
        onSubmitted: _send,
        decoration: InputDecoration(
          hintText: l.chatHint,
          counterText: '',
          suffixIcon: chat.busy
              ? IconButton(
                  key: const Key('chat.stop'),
                  tooltip: l.chatStop,
                  icon: const Icon(Icons.stop),
                  onPressed: chat.stop,
                )
              : IconButton(
                  key: const Key('chat.send'),
                  tooltip: l.send,
                  icon: const Icon(Icons.arrow_upward),
                  onPressed: () => _send(_text.text),
                ),
        ),
      ),
    );
  }
}

class _Bubble extends StatelessWidget {
  const _Bubble(this.item, {required this.warn});
  final ChatText item;
  final bool warn;

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final color = item.mine ? cs.onPrimaryContainer : cs.onSurface;
    return Align(
      alignment: item.mine
          ? AlignmentDirectional.centerEnd
          : AlignmentDirectional.centerStart,
      child: Container(
        margin: EdgeInsetsDirectional.only(
          bottom: 8,
          start: item.mine ? 48 : 0,
          end: item.mine ? 0 : 24,
        ),
        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
        decoration: BoxDecoration(
          color: item.mine ? cs.primaryContainer : cs.surfaceContainerHigh,
          borderRadius: Corners.of(context, 16),
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            SelectableText(
              item.text.replaceAll('**', '').trim(),
              style: TextStyle(color: color),
            ),
            if (warn)
              Text(
                context.l10n.aiRisky,
                key: const Key('ai.risky'),
                style: TextStyle(color: color, fontWeight: FontWeight.w600),
              ),
          ],
        ),
      ),
    );
  }
}

class _Used extends StatelessWidget {
  const _Used(this.use);
  final ChatLookup use;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final mail = use.mail;
    final style = Theme.of(context).textTheme.bodySmall;
    final row = Padding(
      padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 6),
      child: Row(
        spacing: 8,
        children: [
          Icon(mail == null ? Icons.search : Icons.mail_outline, size: 16),
          Expanded(
            child: Text(
              mail != null
                  ? l.chatRead(
                      mail.subject.isEmpty ? l.noSubject : mail.subject,
                      mail.from,
                    )
                  : use.query.isEmpty
                  ? l.chatListed
                  : l.chatSearched(use.query),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: style,
            ),
          ),
        ],
      ),
    );
    return mail == null
        ? row
        : InkWell(onTap: () => openMailSource(context, mail), child: row);
  }
}

class _ProposalCard extends ConsumerWidget {
  const _ProposalCard(this.item, this.chat);
  final ChatProposal item;
  final ChatController chat;

  static const _shown = 5;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final t = Theme.of(context);
    return Card.outlined(
      key: const Key('chat.proposal'),
      margin: const EdgeInsets.only(bottom: 8),
      clipBehavior: Clip.antiAlias,
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 12),
        child: switch (item.what) {
          final ChangeProposal p => _change(context, ref, p, t),
          final DraftProposal p => _draft(context, p, t),
        },
      ),
    );
  }

  static const _side = EdgeInsets.symmetric(horizontal: 16);

  Widget _change(
    BuildContext context,
    WidgetRef ref,
    ChangeProposal p,
    ThemeData t,
  ) {
    final l = context.l10n;
    final locale = Localizations.localeOf(context).toLanguageTag();
    final n = p.mail.length;
    final what = switch (p.action) {
      'archive' => l.chatArchive(n),
      'inbox' => l.chatInbox(n),
      'mark_read' => l.chatMarkRead(n),
      'mark_unread' => l.chatMarkUnread(n),
      'star' => l.chatStar(n),
      'unstar' => l.chatUnstar(n),
      'add_label' => l.chatLabel(n, p.label),
      'remove_label' => l.chatUnlabel(n, p.label),
      'delete' => l.chatDelete(n),
      _ => null,
    };
    // A newer server's.
    if (what == null) return Padding(padding: _side, child: Text(p.action));
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: _side,
          child: Text(what, style: t.textTheme.titleSmall),
        ),
        for (final m in p.mail.take(_shown))
          MailSourceTile(
            m.mail,
            date: formatRelativeDate(m.date, locale: locale),
          ),
        if (n > _shown)
          Theme(
            data: t.copyWith(dividerColor: Colors.transparent),
            child: ExpansionTile(
              dense: true,
              title: Text(l.chatMore(n - _shown)),
              children: [
                for (final m in p.mail.skip(_shown))
                  MailSourceTile(
                    m.mail,
                    date: formatRelativeDate(m.date, locale: locale),
                  ),
              ],
            ),
          ),
        Padding(
          padding: _side,
          child: Align(
            alignment: AlignmentDirectional.centerEnd,
            child: switch (item.state) {
              ProposalState.open => FilledButton(
                key: const Key('chat.confirm'),
                onPressed: () => _run(context, ref, p),
                child: Text(l.chatConfirm),
              ),
              ProposalState.working => const SizedBox.square(
                dimension: 24,
                child: CircularProgressIndicator(strokeWidth: 2),
              ),
              ProposalState.done => Row(
                mainAxisAlignment: MainAxisAlignment.end,
                children: [
                  const Icon(Icons.check, size: 18),
                  const SizedBox(width: 4),
                  Text(l.chatDone),
                  if (p.undo != null)
                    TextButton(
                      key: const Key('chat.undo'),
                      onPressed: () => _run(context, ref, p, undo: true),
                      child: Text(l.undo),
                    ),
                ],
              ),
              ProposalState.undone => Text(l.chatUndone),
            },
          ),
        ),
      ],
    );
  }

  Future<void> _run(
    BuildContext context,
    WidgetRef ref,
    ChangeProposal p, {
    bool undo = false,
  }) async {
    final api = ref.read(apiProvider);
    final container = ProviderScope.containerOf(context, listen: false);
    final toasts = context.toasts;
    final l = context.l10n;
    final before = item.state;
    void to(ProposalState s) {
      item.state = s;
      chat.changed();
    }

    to(ProposalState.working);
    final ids = {for (final m in p.mail) m.mail.threadId}.toList();
    try {
      final int skipped;
      if (p.action == 'delete') {
        final r = await api.threadActions(
          ids,
          undo ? ThreadOp.inbox : ThreadOp.trash,
        );
        skipped = r.skipped.length;
      } else {
        skipped = await api.aiChatConfirm(
          action: undo ? p.undo! : p.action,
          label: p.label,
          threadIds: ids,
        );
      }
      to(undo ? ProposalState.undone : ProposalState.done);
      if (skipped > 0) toasts.error(l.chatSkipped(skipped));
      unawaited(
        container
            .read(
              threadListProvider(container.read(selectedViewProvider)).notifier,
            )
            .refresh(),
      );
    } on ApiException catch (e) {
      to(before);
      toasts.error(describeError(l, e));
    }
  }

  Widget _draft(BuildContext context, DraftProposal p, ThemeData t) {
    final l = context.l10n;
    return Padding(
      padding: _side,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 8,
        children: [
          Text(
            p.subject.isEmpty ? l.noSubject : p.subject,
            style: t.textTheme.titleSmall,
          ),
          if (p.to.isNotEmpty || p.cc.isNotEmpty)
            Text(
              l.chatTo([...p.to, ...p.cc].join(', ')),
              style: t.textTheme.bodySmall,
            ),
          Text(p.text, maxLines: 12, overflow: TextOverflow.ellipsis),
          Align(
            alignment: AlignmentDirectional.centerEnd,
            child: FilledButton(
              key: const Key('chat.openDraft'),
              onPressed: () => openComposer(
                context,
                ComposeDraft(
                  accountId: p.accountId,
                  to: p.to,
                  cc: p.cc,
                  subject: p.subject,
                  body: p.text,
                  inReplyToMessage: p.inReplyToMessage,
                  format: BodyFormat.plain,
                ),
              ),
              child: Text(l.chatOpenDraft),
            ),
          ),
        ],
      ),
    );
  }
}
