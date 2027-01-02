import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_client.dart';
import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/haptics.dart';
import '../../core/offline/offline_cache.dart';
import '../../core/toast/toast.dart';
import '../../core/util/dates.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';
import '../mail/mail_controllers.dart';
import '../mail/mail_view.dart';
import 'compose_draft.dart';
import 'compose_screen.dart';
import 'outbox.dart';

/// The provider's words without the server's wrapping ("upstream provider
/// error: transient error: …"), which say nothing to the user.
String shortError(String? error) {
  var s = (error ?? '').trim();
  for (final p in [
    RegExp(r'^upstream provider error:\s*', caseSensitive: false),
    RegExp(r'^(transient|permanent) error:\s*', caseSensitive: false),
  ]) {
    s = s.replaceFirst(p, '');
  }
  return s;
}

/// Nobody can tell whether it went out: trying again could send it twice.
bool mayBeSent(String? error) =>
    error?.startsWith('interrupted while sending') ?? false;

/// "Not sent: …", if that much is sure.
String notSent(AppLocalizations l, String? error) => mayBeSent(error)
    ? l.sendErrorInterrupted
    : l.outboxFailed(sendError(l, error));

/// [shortError] in the user's words where the server's are known.
String sendError(AppLocalizations l, String? error) => switch (error) {
  'the server was not running when it was due' => l.sendErrorLate,
  _ when mayBeSent(error) => l.sendErrorInterrupted,
  final e? when e.endsWith('from is not an address of this account') =>
    l.sendErrorFrom,
  final e? when encryptError(l, e) != null => encryptError(l, e)!,
  _ => shortError(error),
};

final sendToastsProvider = Provider<SendToasts>((ref) {
  final s = SendToasts(ref);
  ref.onDispose(s._dispose);
  return s;
});

class _Tracked {
  _Tracked(this.toast, this.l, this.reopen);
  final int toast;
  final AppLocalizations l;
  final ComposeOpener reopen;
  Timer? check;
}

/// The toast that follows a sent message: amber "Sending…" with Undo while
/// it waits in the outbox, then green "Sent" or red "Couldn't send" when the
/// server says how it went (an `outbox_status` event). If no word comes (the
/// live connection is down), the outbox is checked now and then instead.
class SendToasts {
  SendToasts(this._ref);
  final Ref _ref;
  final _tracked = <String, _Tracked>{};

  ToastController get _toasts => _ref.read(toastsProvider.notifier);
  MailmuxApi get _api => _ref.read(apiProvider);

  /// Shows the toast for a send that just returned [result].
  void start({
    required SendResult result,
    required ComposeOpener reopen,
    required AppLocalizations l,
    required String locale,
    required bool scheduled,
  }) {
    final id = result.outboxId;
    if (id == null) {
      // Sent straight away (no undo delay).
      Haptics.light(_ref);
      _toasts.show(
        l.messageSent,
        tone: ToastTone.success,
        icon: Icons.check_circle_outline,
        key: const Key('sent.snack'),
        action: _viewSent(l),
      );
      return;
    }
    final at = result.sendAt;
    final undo = ToastAction(
      l.undo,
      key: const Key('sent.undo'),
      () => _undo(id),
    );
    if (scheduled && at != null) {
      // Goes out later; failures then come as their own toast.
      _toasts.show(
        l.scheduledFor(formatFullDate(at, locale: locale)),
        icon: Icons.schedule_send_outlined,
        key: const Key('sent.snack'),
        action: undo,
        duration: const Duration(seconds: 8),
      );
      return;
    }
    final toast = _toasts.show(
      l.sendingEllipsis,
      tone: ToastTone.progress,
      icon: Icons.send_outlined,
      key: const Key('sent.snack'),
      action: undo,
      sticky: true,
      deadline: at,
    );
    final t = _tracked[id] = _Tracked(toast, l, reopen);
    final wait = at == null ? Duration.zero : at.difference(DateTime.now());
    // Undo stops making sense once the server starts sending.
    t.check = Timer(wait, () => _afterDeadline(id));
  }

  /// The toast for a message that waits on this device for the server.
  void waiting(
    String id, {
    required ComposeOpener reopen,
    required AppLocalizations l,
  }) => _toasts.show(
    l.letterWaiting,
    icon: Icons.schedule_send_outlined,
    key: const Key('sent.snack'),
    action: ToastAction(l.undo, key: const Key('sent.undo'), () async {
      final letter = _ref.read(offlineCacheProvider).letters.take(id);
      if (letter == null) {
        _toasts.show(l.alreadySending);
      } else {
        await reopen(ComposeDraft.fromLetter(letter));
      }
    }),
    duration: const Duration(seconds: 8),
  );

  void _afterDeadline(String id) {
    final t = _tracked[id];
    if (t == null) return;
    _toasts.update(
      t.toast,
      (o) => o.copyWith(clearAction: true, clearDeadline: true),
    );
    _schedulePoll(id, const Duration(seconds: 15));
  }

  void _schedulePoll(String id, Duration after) {
    final t = _tracked[id];
    if (t == null) return;
    t.check?.cancel();
    t.check = Timer(after, () => _poll(id));
  }

  /// No event came: look at the outbox. Gone means sent.
  Future<void> _poll(String id) async {
    if (!_tracked.containsKey(id)) return;
    try {
      final items = await _api.outbox();
      final item = items.where((i) => i.id == id).firstOrNull;
      if (item == null) {
        onStatus(OutboxStatusEvent(id, 'sent', null));
        return;
      }
      if (item.status == OutboxStatus.failed) {
        onStatus(OutboxStatusEvent(id, 'failed', item.lastError));
        return;
      }
    } on ApiException {
      // Try again later.
    }
    _schedulePoll(id, const Duration(seconds: 30));
  }

  /// The server's word on a queued message.
  void onStatus(OutboxStatusEvent e) {
    final t = _tracked[e.outboxId];
    final l = t?.l ?? _toasts.l10n;
    if (l == null) return;
    if (t != null && !_toasts.contains(t.toast)) {
      // Swiped away: the user stopped watching; still say if it failed.
      _forget(e.outboxId);
      if (e.status != 'failed') return;
      _failed(e, l, null);
      return;
    }
    switch (e.status) {
      case 'sent':
        if (t == null) return;
        _forget(e.outboxId);
        Haptics.light(_ref);
        _toasts.update(
          t.toast,
          (o) => o.copyWith(
            message: l.messageSent,
            tone: ToastTone.success,
            icon: Icons.check_circle_outline,
            action: _viewSent(l),
            duration: const Duration(seconds: 5),
            clearDeadline: true,
          ),
        );
      case 'retrying':
        if (t == null) return;
        _toasts.update(
          t.toast,
          (o) => o.copyWith(
            message: l.sendRetrying(shortError(e.error)),
            tone: ToastTone.progress,
            icon: Icons.schedule_send_outlined,
            sticky: true,
            clearAction: true,
            clearDeadline: true,
          ),
        );
        _schedulePoll(e.outboxId, const Duration(seconds: 60));
      case 'failed':
        _forget(e.outboxId);
        _failed(e, l, t?.toast);
    }
  }

  void _failed(OutboxStatusEvent e, AppLocalizations l, int? toast) {
    late final int shown;
    Haptics.medium(_ref);
    final retry = mayBeSent(e.error)
        ? ToastAction(l.openSent, key: const Key('sent.look'), _openSent)
        : ToastAction(
            l.retry,
            key: const Key('sent.retry'),
            () => _retry(e.outboxId, l, shown),
          );
    final message = notSent(l, e.error);
    if (toast == null) {
      shown = _toasts.error(message, action: retry);
    } else {
      shown = toast;
      _toasts.update(
        toast,
        (o) => o.copyWith(
          message: message,
          tone: ToastTone.error,
          icon: Icons.error_outline,
          action: retry,
          duration: const Duration(seconds: 12),
          clearDeadline: true,
        ),
      );
    }
  }

  Future<void> _retry(String id, AppLocalizations l, int failedToast) async {
    final toasts = _toasts;
    // The red toast turns amber again rather than leaving.
    Toast sending(Toast o) => o.copyWith(
      message: l.sendingEllipsis,
      tone: ToastTone.progress,
      icon: Icons.send_outlined,
      clearAction: true,
      sticky: true,
    );
    final int toast;
    if (toasts.contains(failedToast)) {
      toasts.update(failedToast, sending);
      toast = failedToast;
    } else {
      toast = toasts.show(
        l.sendingEllipsis,
        tone: ToastTone.progress,
        icon: Icons.send_outlined,
        sticky: true,
      );
    }
    try {
      await _api.sendOutboxNow(id);
    } on ApiException catch (e) {
      Haptics.medium(_ref);
      toasts.update(
        toast,
        (o) => o.copyWith(
          message: describeError(l, e),
          tone: ToastTone.error,
          icon: Icons.error_outline,
          duration: defaultDuration(ToastTone.error),
        ),
      );
      return;
    }
    _tracked[id] = _Tracked(toast, l, (_) async {});
    _schedulePoll(id, const Duration(seconds: 15));
    _ref.invalidate(outboxProvider);
  }

  Future<void> _undo(String id) async {
    final t = _tracked[id];
    if (t == null) return;
    _forget(id);
    _toasts.dismiss(t.toast);
    await takeBackAndEdit(_api, id, reopen: t.reopen, toasts: _toasts, l: t.l);
  }

  ToastAction _viewSent(AppLocalizations l) =>
      ToastAction(l.view, key: const Key('sent.view'), _openSent);

  void _openSent() {
    _ref.read(selectedThreadProvider.notifier).select(null);
    _ref.read(selectedViewProvider.notifier).selectFolder(Folder.sent);
  }

  void _forget(String id) => _tracked.remove(id)?.check?.cancel();

  void _dispose() {
    for (final t in _tracked.values) {
      t.check?.cancel();
    }
    _tracked.clear();
  }
}
