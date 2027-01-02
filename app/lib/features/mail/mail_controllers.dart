import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/api/api_client.dart';
import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../accounts/account_scope.dart';
import '../accounts/accounts_controller.dart';
import '../auth/session_controller.dart';
import '../live/live_events.dart';
import 'mail_view.dart';
import 'inbox_tabs.dart';

/// The view selected in the navigation drawer/rail or by searching.
final selectedViewProvider = NotifierProvider<SelectedView, MailView>(
  SelectedView.new,
);

class SelectedView extends Notifier<MailView> {
  @override
  MailView build() {
    // Switching accounts keeps the folder (or search) and changes its scope.
    ref.listen(accountScopeProvider, (prev, next) {
      if (prev != next) state = state.withScope(next);
    });
    return MailView.unifiedInbox.withScope(ref.read(accountScopeProvider));
  }

  void select(MailView v) => state = v;

  /// [f] within the accounts picked in the switcher.
  void selectFolder(Folder f) {
    final s = ref.read(accountScopeProvider);
    state = MailView.folder(
      f,
      accountId: s.accountId,
      address: s.address,
      groupId: s.groupId,
    );
  }

  /// Searches [query] within the picked accounts, or everywhere. A new
  /// search stays [byMeaning] if the last one was.
  void search(String query, {bool everywhere = false, bool? byMeaning}) {
    final s = everywhere ? AccountScope.all : ref.read(accountScopeProvider);
    state = MailView.search(
      query,
      accountId: s.accountId,
      address: s.address,
      groupId: s.groupId,
      byMeaning: byMeaning ?? state.byMeaning,
    );
  }
}

/// The thread open in the reading pane (wide layouts).
final selectedThreadProvider = NotifierProvider<SelectedThread, String?>(
  SelectedThread.new,
);

class SelectedThread extends Notifier<String?> {
  @override
  String? build() {
    ref.watch(selectedViewProvider); // switching views clears the selection
    return null;
  }

  void select(String? id) => state = id;
}

/// Threads ticked for a bulk action in the list. Switching views clears it.
final threadSelectionProvider = NotifierProvider<ThreadSelection, Set<String>>(
  ThreadSelection.new,
);

class ThreadSelection extends Notifier<Set<String>> {
  AllThreads? _all;

  /// Set while the selection goes beyond what the list has loaded.
  AllThreads? get all => _all;

  @override
  Set<String> build() {
    ref.watch(selectedViewProvider);
    _all = null;
    return const {};
  }

  /// The ticked conversations; of the list's [items] those still there.
  List<String> among(List<ThreadSummary> items) => _all != null
      ? state.toList()
      : [
          for (final t in items)
            if (state.contains(t.id)) t.id,
        ];

  void setEverything(AllThreads all) {
    _all = all;
    state = all.ids.toSet();
  }

  void toggle(String id) =>
      state = state.contains(id) ? ({...state}..remove(id)) : {...state, id};

  void setAll(Iterable<String> ids) {
    _all = null;
    state = {...ids};
  }

  void clear() {
    _all = null;
    state = const {};
  }
}

class ThreadListState {
  const ThreadListState({
    this.items = const [],
    this.loading = true,
    this.loadingMore = false,
    this.hasMore = true,
    this.error,
    this.highlight = const [],
    this.canSearchMeaning = false,
    this.pending = 0,
    this.begins = false,
  });

  final List<ThreadSummary> items;
  final bool loading;
  final bool loadingMore;
  final bool hasMore;
  final Object? error;

  /// Search terms to highlight (from `/search`).
  final List<String> highlight;

  /// The server can search by meaning.
  final bool canSearchMeaning;

  /// Messages a search by meaning cannot find yet.
  final int pending;

  /// Found by the beginnings of the words looked for.
  final bool begins;

  ThreadListState copyWith({
    List<ThreadSummary>? items,
    bool? loading,
    bool? loadingMore,
    bool? hasMore,
    Object? error,
    bool clearError = false,
    List<String>? highlight,
  }) => ThreadListState(
    items: items ?? this.items,
    loading: loading ?? this.loading,
    loadingMore: loadingMore ?? this.loadingMore,
    hasMore: hasMore ?? this.hasMore,
    error: clearError ? null : (error ?? this.error),
    highlight: highlight ?? this.highlight,
    canSearchMeaning: canSearchMeaning,
    pending: pending,
    begins: begins,
  );
}

final threadListProvider =
    NotifierProvider.family<ThreadListController, ThreadListState, MailView>(
      ThreadListController.new,
    );

/// Thread list with `before` paging and refetch on live `changed` events.
class ThreadListController extends Notifier<ThreadListState> {
  ThreadListController(this.view);
  final MailView view;

  static const pageSize = 50;
  static const maxPage = 200;
  int _generation = 0;

  /// In a list of unread mail: what was opened there. It stays until the
  /// list is left, so that nothing moves away under the reader.
  final _opened = <String>{};

  /// The inbox tab to fetch: the view's, else Primary while tabs are on.
  String? get _category =>
      view.category ??
      (view.folder == Folder.inbox &&
              !view.isSearch &&
              ref.read(inboxTabsProvider)
          ? 'primary'
          : null);

  @override
  ThreadListState build() {
    ref.watch(apiProvider);
    if (view.folder == Folder.inbox) ref.watch(inboxTabsProvider);
    ref.listen(liveEventsProvider.select((s) => s.revision), (prev, next) {
      if (prev != next) unawaited(refresh());
    });
    if (view.unread) {
      ref.listen(selectedViewProvider, (prev, next) {
        if (next != view || prev == view) return;
        _opened.clear();
        removeLocally({
          for (final t in state.items)
            if (!t.unread) t.id,
        });
        unawaited(refresh());
      });
    }
    Future.microtask(refresh);
    return const ThreadListState();
  }

  /// Fetches the list again, as far down as it is already loaded.
  Future<void> refresh() async {
    final gen = ++_generation;
    final api = ref.read(apiProvider);
    try {
      if (view.isSearch) {
        final limit = state.items.length.clamp(pageSize, maxPage);
        final r = await api.search(
          view.query!,
          limit: limit,
          account: view.accountId,
          address: view.address,
          group: view.groupId,
          meaning: view.byMeaning,
        );
        if (!ref.mounted || gen != _generation) return;
        final (items, more) = await _downTo(
          r.threads,
          // Found by meaning is a single page.
          r.pending == null && r.threads.length >= limit,
          gen,
        );
        if (!ref.mounted || gen != _generation) return;
        state = ThreadListState(
          items: items,
          loading: false,
          hasMore: more,
          highlight: r.highlight,
          canSearchMeaning: r.canSearchMeaning,
          pending: r.pending ?? 0,
          begins: r.begins,
        );
      } else {
        final limit = state.items.length.clamp(pageSize, maxPage);
        final first = await api.threads(
          role: view.folder?.name,
          account: view.accountId,
          address: view.address,
          group: view.groupId,
          mailboxId: view.mailboxId,
          label: view.labelId,
          unread: view.unread,
          oldest: view.oldest,
          category: _category,
          limit: limit,
        );
        if (!ref.mounted || gen != _generation) return;
        final (items, more) = await _downTo(first, first.length >= limit, gen);
        if (!ref.mounted || gen != _generation) return;
        state = ThreadListState(
          items: _withOpened(items),
          loading: false,
          hasMore: more,
        );
      }
    } on ApiException catch (e) {
      if (e is UnauthorizedException) {
        unawaited(ref.read(sessionProvider.notifier).expire());
      }
      if (!ref.mounted || gen != _generation) return;
      state = state.copyWith(loading: false, loadingMore: false, error: e);
    }
  }

  List<ThreadSummary> _withOpened(List<ThreadSummary> items) {
    if (_opened.isEmpty) return items;
    final now = {for (final t in items) t.id};
    final all = [...items];
    for (final t in state.items) {
      if (!_opened.contains(t.id) || now.contains(t.id)) continue;
      final at = t.lastDate;
      final i = at == null
          ? -1
          : all.indexWhere(
              (x) => view.oldest
                  ? x.lastDate?.isAfter(at) ?? true
                  : x.lastDate?.isBefore(at) ?? true,
            );
      all.insert(i < 0 ? all.length : i, t);
    }
    return all;
  }

  /// Adds pages to [items] until they reach as far as the list does now, so
  /// a refresh does not move someone who scrolled a long way down.
  Future<(List<ThreadSummary>, bool more)> _downTo(
    List<ThreadSummary> items,
    bool more,
    int gen,
  ) async {
    while (more && items.length < state.items.length) {
      final limit = (state.items.length - items.length).clamp(
        pageSize,
        maxPage,
      );
      final page = await _page(items.last, limit);
      if (!ref.mounted || gen != _generation || page == null) break;
      items = _append(items, page);
      more = page.length >= limit;
    }
    return (items, more);
  }

  List<ThreadSummary> _append(
    List<ThreadSummary> items,
    List<ThreadSummary> page,
  ) {
    final seen = {for (final t in items) t.id};
    return [...items, ...page.where((t) => !seen.contains(t.id))];
  }

  /// The [limit] threads after [last]; null if it has no date to go by.
  Future<List<ThreadSummary>?> _page(ThreadSummary last, int limit) async {
    final before = last.lastDateRaw;
    if (before == null) return null;
    final api = ref.read(apiProvider);
    return view.isSearch
        ? (await api.search(
            view.query!,
            before: before,
            beforeId: last.id,
            limit: limit,
            account: view.accountId,
            address: view.address,
            group: view.groupId,
          )).threads
        : await api.threads(
            role: view.folder?.name,
            account: view.accountId,
            address: view.address,
            group: view.groupId,
            mailboxId: view.mailboxId,
            label: view.labelId,
            unread: view.unread,
            oldest: view.oldest,
            category: _category,
            before: before,
            beforeId: last.id,
            limit: limit,
          );
  }

  Future<void> loadMore() async {
    final s = state;
    if (s.loading || s.loadingMore || !s.hasMore || s.items.isEmpty) {
      return;
    }
    state = s.copyWith(loadingMore: true, clearError: true);
    final gen = _generation;
    try {
      final more = await _page(s.items.last, pageSize);
      if (!ref.mounted || gen != _generation) return;
      state = state.copyWith(
        items: more == null ? null : _append(state.items, more),
        loadingMore: false,
        hasMore: more != null && more.length >= pageSize,
      );
    } on ApiException catch (e) {
      if (!ref.mounted) return;
      state = state.copyWith(loadingMore: false, error: e);
    }
  }

  void _replace(String id, ThreadSummary Function(ThreadSummary) f) {
    state = state.copyWith(
      items: [for (final t in state.items) t.id == id ? f(t) : t],
    );
  }

  /// Every conversation here, or every [unread] one, loaded or not.
  Future<AllThreads> everything({bool unread = false}) {
    final api = ref.read(apiProvider);
    return view.isSearch
        ? api.allFound(
            view.query!,
            account: view.accountId,
            address: view.address,
            group: view.groupId,
          )
        : api.allThreads(
            role: view.folder?.name,
            account: view.accountId,
            address: view.address,
            group: view.groupId,
            mailboxId: view.mailboxId,
            label: view.labelId,
            unread: unread || view.unread,
            oldest: view.oldest,
            category: _category,
          );
  }

  /// Local update after [ids] were marked or starred together.
  void setFlagsLocally(Set<String> ids, {bool? seen, bool? flagged}) {
    state = state.copyWith(
      items: [
        for (final t in state.items)
          if (ids.contains(t.id))
            t.copyWith(
              unreadCount: switch (seen) {
                true => 0,
                false when !t.unread => 1,
                _ => null,
              },
              flagged: flagged,
            )
          else
            t,
      ],
    );
  }

  /// Optimistically drops threads that an action moved out of this view.
  void removeLocally(Set<String> ids) {
    _generation++; // an in-flight refresh would bring them back
    _opened.removeAll(ids);
    state = state.copyWith(
      loadingMore: false,
      items: [
        for (final t in state.items)
          if (!ids.contains(t.id)) t,
      ],
    );
  }

  /// Local update after labels were put on or taken off: [label] is on
  /// ([add]) or off every thread in [ids].
  void setLabelLocally(Set<String> ids, String label, {required bool add}) {
    for (final id in ids) {
      _replace(
        id,
        (t) => t.copyWith(
          labels: add
              ? {...t.labels, label}.toList()
              : [
                  for (final x in t.labels)
                    if (x != label) x,
                ],
        ),
      );
    }
  }

  /// Local update after the thread was opened and marked read.
  void markReadLocally(String id) {
    if (view.unread) _opened.add(id);
    _replace(id, (t) => t.copyWith(unreadCount: 0));
  }

  /// The thread was marked unread elsewhere (the reading pane).
  void setUnreadLocally(String id) => _replace(
    id,
    (t) => t.copyWith(unreadCount: t.unreadCount > 0 ? t.unreadCount : 1),
  );

  /// Marks a read thread unread (its newest message), or an unread one read.
  Future<void> toggleRead(ThreadSummary thread) async {
    final before = thread.unreadCount;
    final seen = thread.unread;
    _replace(thread.id, (t) => t.copyWith(unreadCount: seen ? 0 : 1));
    try {
      await ref.read(apiProvider).setThreadFlags(thread.id, seen: seen);
    } on ApiException {
      if (ref.mounted) {
        _replace(thread.id, (t) => t.copyWith(unreadCount: before));
      }
      rethrow;
    }
  }

  /// Stars or unstars a whole thread (server flags the newest message, or
  /// clears every flagged one).
  Future<void> toggleStar(ThreadSummary thread) async {
    final target = !thread.flagged;
    _replace(thread.id, (t) => t.copyWith(flagged: target));
    try {
      await setThreadStar(ref.read(apiProvider), thread.id, target);
    } on ApiException {
      if (ref.mounted) _replace(thread.id, (t) => t.copyWith(flagged: !target));
      rethrow;
    }
  }
}

Future<void> setThreadStar(MailmuxApi api, String threadId, bool flagged) =>
    api.setThreadFlags(threadId, flagged: flagged);

/// Every account's folders and labels (`GET /mailboxes`); refetched when
/// the account list changes.
final mailboxesProvider = FutureProvider.autoDispose<List<Mailbox>>((ref) {
  ref.watch(accountsProvider);
  return ref.watch(apiProvider).mailboxes();
});

/// Messages of a thread, oldest first.
final threadMessagesProvider = FutureProvider.autoDispose
    .family<List<MessageRow>, String>((ref, id) {
      ref.watch(liveEventsProvider.select((s) => s.revision));
      return ref.watch(apiProvider).thread(id);
    });

/// Full body of one message (kept while the thread is open).
final messageBodyProvider = FutureProvider.autoDispose
    .family<MessageBody, String>((ref, id) {
      return ref.watch(apiProvider).message(id);
    });

/// The same with its remote images, fetched when the user asks for them.
final messageWithImagesProvider = FutureProvider.autoDispose
    .family<MessageBody, String>((ref, id) {
      return ref.watch(apiProvider).message(id, images: true);
    });

/// Mailmux drafts (`GET /drafts`), newest first. Refetched on live `changed`
/// events like the thread list; empty on servers that predate drafts.
final mailmuxDraftsProvider = FutureProvider.autoDispose<List<Draft>>((
  ref,
) async {
  ref.watch(liveEventsProvider.select((s) => s.revision));
  try {
    return await ref.watch(apiProvider).listDrafts();
  } on NotFoundException {
    return const [];
  }
});
