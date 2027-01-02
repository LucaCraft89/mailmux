import '../ai/ai.dart';
import '../settings/pgp_keys.dart';
import '../../core/motion/motion.dart';

import 'dart:async';
import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_client.dart';
import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/util/emails.dart';
import '../../l10n/l10n.dart';
import '../accounts/account_scope.dart';
import '../../core/prefs/ui_prefs.dart';
import '../accounts/accounts_controller.dart';
import '../auth/session_controller.dart';
import '../mail/after_action.dart';
import '../mail/mail_controllers.dart';
import '../mail/thread_actions.dart';
import '../mail/thread_view.dart';
import 'body_editor.dart';
import 'compose_draft.dart';
import 'forgotten_file.dart';
import 'format_default.dart';
import 'composer_windows.dart';
import 'outbox.dart';
import 'send_toasts.dart';
import 'outgoing.dart';
import 'recipient_field.dart';
import 'saved_texts.dart';
import 'encrypt_bar.dart';
import 'signature.dart';
import '../settings/contacts_screen.dart' show contactGroupsProvider;
import '../../core/offline/letters.dart';
import '../../core/offline/offline_cache.dart';
import '../../core/toast/toast.dart';
import '../live/live_events.dart';
import '../../core/widgets/page_column.dart';

/// Opens the composer: a docked window on wide layouts (see
/// [ComposerWindows]), a full-screen page otherwise. Completes when it closes.
Future<void> openComposer(
  BuildContext context, [
  ComposeDraft draft = const ComposeDraft(),
]) {
  final host = ComposerWindows.maybeOf(context);
  if (host != null) return host.open(draft);
  return Navigator.of(context).push(
    MaterialPageRoute<void>(
      fullscreenDialog: true,
      settings: const RouteSettings(name: ComposeScreen.route),
      builder: (_) => ComposeScreen(draft: draft),
    ),
  );
}

/// Reopens a draft where [context] would have opened it, even after the
/// widget behind [context] is gone (a closed composer's Undo).
typedef ComposeOpener = Future<void> Function(ComposeDraft draft);

ComposeOpener composeOpener(BuildContext context) {
  final host = ComposerWindows.maybeOf(context);
  final navigator = Navigator.of(context);
  return (draft) => host != null && host.mounted
      ? host.open(draft)
      : openComposer(navigator.context, draft);
}

/// `kept`: on this device, until the server is back.
enum _SaveStatus { none, saving, saved, kept, failed }

/// Plain-text composer (Markdown/WYSIWYG comes later).
///
/// Autosaves to Mailmux drafts: [autosaveDelay] after the last edit and when
/// the composer closes. The first save creates the draft, later ones update
/// it with the last revision seen. If another device saved meanwhile (409),
/// autosave stops and a banner offers to load that version or to continue
/// as a new draft; nothing is overwritten.
class ComposeScreen extends ConsumerStatefulWidget {
  const ComposeScreen({
    super.key,
    this.draft = const ComposeDraft(),
    this.embedded = false,
    this.title,
    this.onClose,
  });
  final ComposeDraft draft;

  static const route = 'compose';

  /// Inside a compose window: no app bar, actions along the bottom.
  final bool embedded;

  /// Receives the subject as typed, for a window's title bar.
  final ValueNotifier<String>? title;

  /// Closes the composer; defaults to popping its route.
  final VoidCallback? onClose;

  static const autosaveDelay = Duration(seconds: 2);

  @override
  ConsumerState<ComposeScreen> createState() => _ComposeScreenState();
}

class _ComposeScreenState extends ConsumerState<ComposeScreen> {
  late final RecipientController _to = RecipientController(widget.draft.to);
  late final RecipientController _cc = RecipientController(widget.draft.cc);
  late final RecipientController _bcc = RecipientController(widget.draft.bcc);
  late final TextEditingController _subject = TextEditingController(
    text: widget.draft.subject,
  );
  late final TextEditingController _body = TextEditingController(
    text: '${widget.draft.written}${widget.draft.body}',
  );
  late bool _showCc = widget.draft.cc.isNotEmpty || widget.draft.bcc.isNotEmpty;
  String? _accountId;

  /// One of the account's other addresses, null for the main one.
  late String? _from = widget.draft.from;

  /// Days to wait for an answer before the message comes up again.
  late int? _remindDays = widget.draft.remindDays;
  late bool _askReceipt = widget.draft.askReceipt;
  late bool _trackOpens = widget.draft.trackOpens;

  // ---- Encryption ----
  late bool _encrypt = widget.draft.encrypt;

  /// Who has no key; null while they are looked up.
  List<String>? _keyless;
  bool _keysFailed = false;

  /// The addresses [_keyless] is about.
  String? _keysFor;
  Timer? _keyTimer;

  void _checkKeys({bool again = false}) {
    if (!_encrypt) return;
    final all = {
      for (final c in [_to, _cc, _bcc]) ...c.items.map(bareAddress),
    }.toList()..sort();
    final now = all.join(',');
    if (!again && now == _keysFor) return;
    _keysFor = now;
    _keyTimer?.cancel();
    setState(() {
      _keysFailed = false;
      _keyless = all.isEmpty ? const [] : null;
    });
    if (all.isEmpty) return;
    _keyTimer = Timer(const Duration(milliseconds: 400), () async {
      List<String>? missing;
      try {
        missing = await _api.pgpMissing(all);
      } on ApiException {
        missing = null;
      }
      if (!mounted || now != _keysFor) return;
      setState(() {
        _keyless = missing;
        _keysFailed = missing == null;
      });
    });
  }

  Future<void> _setEncrypt(bool on) async {
    final l = context.l10n;
    final d = widget.draft;
    if (!on && d.secret) {
      if (d.isForward) {
        final ok = await showDialog<bool>(
          context: context,
          builder: (context) => AlertDialog(
            title: Text(l.forwardDecryptedTitle),
            content: Text(l.forwardDecryptedBody),
            actions: [
              TextButton(
                onPressed: () => Navigator.pop(context, false),
                child: Text(l.cancel),
              ),
              FilledButton(
                key: const Key('forward.decrypted'),
                onPressed: () => Navigator.pop(context, true),
                child: Text(l.encryptOff),
              ),
            ],
          ),
        );
        if (ok != true || !mounted) return;
      } else if (d.body.isNotEmpty && _body.text.contains(d.body)) {
        _body.text = _body.text.replaceFirst(d.body, '');
        context.toasts.show(l.replyNotEncrypted);
      }
    }
    // The real subject was a secret too.
    if (d.openSubject case final open? when open != d.subject) {
      if (!on && _subject.text == d.subject) _subject.text = open;
      if (on && _subject.text == open) _subject.text = d.subject;
    }
    setState(() {
      _encrypt = on;
      if (on) _trackOpens = false;
      _error = null;
      _keysFor = null;
    });
    _checkKeys();
    _onEdit();
  }

  Future<void> _addKeyOf(String address) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (_) => TheirKeyDialog(address),
    );
    if (ok == true && mounted) _checkKeys(again: true);
  }

  /// The account, with the address that is written from.
  Account? get _account {
    final a = (ref.read(accountsProvider).value ?? const <Account>[])
        .where((a) => a.id == _accountId)
        .firstOrNull;
    return a?.copyWith(email: _from);
  }

  bool _sending = false;
  String? _error;

  // ---- Body format and files ----
  late BodyFormat _format =
      widget.draft.format ?? ref.read(defaultBodyFormatProvider);
  late List<Attachment> _attachments = [...widget.draft.attachments];

  /// Upload bytes seen this session (picked or fetched), for previews.
  final _bytes = <String, Uint8List>{};
  int _uploading = 0;

  // ---- Signature ----
  late bool _signs = widget.draft.sign;

  /// The account and format [_signature] is for.
  (String, String?, BodyFormat)? _signedFor;

  /// As it stands in the body; replaced when the account or format changes,
  /// unless the user has edited it.
  String _signature = '';
  bool _bodyTapped = false;

  void _sign() {
    final id = _accountId;
    if (!_signs || id == null || _signedFor == (id, _from, _format)) return;
    final account = _account;
    if (account == null) return;
    _signedFor = (id, _from, _format);
    final d = widget.draft;
    final block = signatureBlock(
      fillSignature(
        signatureOf(
          (k) => ref.read(uiPrefsProvider).at(['signatures', k]),
          (ref.read(accountByIdProvider)[id])!,
          _from,
        ).pick(reply: d.inReplyToMessage != null),
        account: account,
        userName: ref.read(currentUserProvider)?.displayName ?? '',
        locale: Localizations.localeOf(context).toLanguageTag(),
      ),
      _format,
      aboveQuote: d.quoted,
    );
    if (block == _signature) return;
    final text = _body.text;
    final int at;
    if (_signature.isNotEmpty) {
      at = text.indexOf(_signature);
    } else if (d.quoted) {
      at = text.endsWith(d.body) ? text.length - d.body.length : -1;
    } else {
      at = text.length;
    }
    if (at < 0) {
      _signs = false;
      return;
    }
    final untouched = !_hasUnsavedChanges;
    final caret = _body.selection.isValid ? _body.selection.start : 0;
    _body.value = TextEditingValue(
      text: text.replaceRange(at, at + _signature.length, block),
      selection: TextSelection.collapsed(offset: caret > at ? at : caret),
    );
    _signature = block;
    if (untouched) {
      _timer?.cancel();
      _savedSnapshot = _snapshot(_content());
    }
  }

  /// The first tap into the empty space under a signature starts writing
  /// above it.
  void _onBodyTap() {
    if (_bodyTapped || _signature.isEmpty || widget.draft.quoted) return;
    _bodyTapped = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || _body.selection.baseOffset < _body.text.length) return;
      if (!_body.text.endsWith(_signature)) return;
      _body.selection = TextSelection.collapsed(
        offset: _body.text.length - _signature.length,
      );
    });
  }

  // ---- Without the server ----
  late final OfflineCache _offline = ref.read(offlineCacheProvider);

  /// What the letter is called on this device, and by the server once sent.
  late String _letterId = widget.draft.letter?.id ?? newUuid();
  late List<String> _replaces =
      widget.draft.letter?.replaces ?? widget.draft.replaces;

  /// What was last handed to the server under [_letterId].
  String? _triedAs;

  void _keep(DraftSave content, {bool send = false, DateTime? at}) =>
      _offline.letters.put(
        Letter(
          id: _letterId,
          savedAt: DateTime.now(),
          content: content.toJson(),
          draftId: _draftId,
          revision: _revision,
          send: send,
          sendAt: at,
          replaces: _replaces,
          tried: send && _triedAs != null,
        ),
      );

  // ---- Draft autosave ----
  late MailmuxApi _api;
  late String? _draftId = widget.draft.draftId;
  late int? _revision = widget.draft.revision;

  /// Content (without the account) as last saved, or as opened.
  late String _savedSnapshot;
  late String? _savedAccountId = widget.draft.accountId;

  /// The user picked another From account since the last save.
  bool _accountDirty = false;
  Timer? _timer;
  Future<void> _chain = Future.value();
  _SaveStatus _status = _SaveStatus.none;
  ApiException? _saveError;

  /// Another device saved this draft since we loaded it.
  bool _conflict = false;

  /// The server has no `/drafts` (older version): stop trying.
  bool _draftsUnsupported = false;

  /// Sent or discarded: never save again.
  bool _finished = false;

  /// Bumped when a newer draft replaces the fields, to reset the From menu.
  int _loadGeneration = 0;

  List<TextEditingController> get _texts => [
    _subject,
    _body,
    _to.text,
    _cc.text,
    _bcc.text,
  ];

  @override
  void initState() {
    super.initState();
    _accountId = widget.draft.accountId;
    // A new message goes out from the inbox that is open.
    if (_accountId == null && widget.draft.letter == null) {
      final scope = ref.read(accountScopeProvider);
      final account = ref.read(accountByIdProvider)[scope.accountId];
      _accountId = account?.id;
      if (account != null && account.aliases.contains(scope.address)) {
        _from = scope.address;
      }
    }
    _offline.letters.open(_letterId);
    // A letter or a text the server does not have yet is not saved.
    _savedSnapshot = widget.draft.letter == null && widget.draft.written.isEmpty
        ? _snapshot(_content())
        : '';
    for (final c in [_to, _cc, _bcc]) {
      c.addListener(_changed);
      c.addListener(_onEdit);
    }
    for (final c in _texts) {
      c.addListener(_onEdit);
    }
    if (widget.draft.files.isNotEmpty) {
      WidgetsBinding.instance.addPostFrameCallback(
        (_) => _ingest(widget.draft.files, inlineImages: false),
      );
    }
    final title = widget.title;
    if (title != null) {
      void sync() => title.value = _subject.text.trim();
      _subject.addListener(sync); // the window starts from draft.subject
    }
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _accountId ??= ref.read(accountsProvider).value?.firstOrNull?.id;
    _sign();
    _api = ref.read(apiProvider);
    _checkKeys();
  }

  void _close() {
    final close = widget.onClose;
    if (close != null) {
      close();
    } else {
      Navigator.of(context).pop();
    }
  }

  void _changed() {
    setState(() {});
    _checkKeys();
  }

  @override
  void dispose() {
    _timer?.cancel();
    _keyTimer?.cancel();
    // Leaving the composer: save what is not saved yet (fire and forget).
    if (!_finished && !_conflict && _hasUnsavedChanges) {
      unawaited(_save(_content()));
    }
    // Then it is sent like the others.
    unawaited(_chain.whenComplete(() => _offline.letters.close(_letterId)));
    for (final c in [_to, _cc, _bcc]) {
      c.dispose();
    }
    _subject.dispose();
    _body.dispose();
    super.dispose();
  }

  List<String> _recipients(RecipientController c) => [
    ...c.items,
    for (final a in splitAddresses(c.text.text))
      if (!c.items.contains(a)) a,
  ];

  DraftSave _content() {
    final out = renderOutgoing(_body.text, _format, _attachments);
    return DraftSave(
      accountId: _accountId,
      from: _from,
      remindDays: _remindDays,
      askReceipt: _askReceipt,
      trackOpens: _trackOpens,
      draftOf: widget.draft.draftOf,
      encrypt: _encrypt,
      to: _recipients(_to),
      cc: _recipients(_cc),
      bcc: _recipients(_bcc),
      subject: _subject.text,
      text: out.text,
      html: out.html,
      inReplyToMessage: widget.draft.inReplyToMessage,
      attachments: out.attachments,
      format: _format.name,
      source: _format == BodyFormat.plain ? null : _body.text,
    );
  }

  // ---- Files ----

  Future<void> _addFiles({required bool images}) async {
    final List<PickedFile> picked;
    try {
      picked = await ref.read(filePickerProvider)(images: images);
    } catch (_) {
      return; // picker closed or unavailable
    }
    await _ingest(picked, inlineImages: images);
  }

  /// Uploads [files]; images go into the body when [inlineImages] (and the
  /// format can show them), everything else becomes an attachment.
  Future<void> _ingest(
    List<PickedFile> files, {
    required bool inlineImages,
  }) async {
    final l = context.l10n;
    final toasts = context.toasts;
    for (final f in files) {
      if (f.bytes.length > 25 * 1024 * 1024) {
        toasts.error(l.fileTooLarge(f.name));
        continue;
      }
      if (!mounted) return;
      setState(() => _uploading++);
      try {
        final a = await _api.upload(
          f.bytes,
          filename: f.name,
          contentType: f.contentType,
        );
        _bytes[a.uploadId] = f.bytes;
        if (!mounted) return;
        setState(() {
          _attachments = [..._attachments, a];
          if (inlineImages && a.isImage && _format != BodyFormat.plain) {
            EditCommands(_body, _format).image(f.name, a.uploadId);
          }
        });
        _onEdit();
      } on ApiException catch (e) {
        toasts.error(l.uploadFailed(describeError(l, e)));
      } finally {
        if (mounted) setState(() => _uploading--);
      }
    }
  }

  void _removeAttachment(Attachment a) {
    setState(() {
      _attachments = [..._attachments.where((x) => x.uploadId != a.uploadId)];
      // Drop the image from the body too.
      final id = RegExp.escape(uploadRef(a.uploadId));
      final ref = RegExp(
        r'!\[[^\]]*\]\(' + id + r'\)|<img[^>]*' + id + r'[^>]*>',
      );
      _body.text = _body.text.replaceAll(ref, '');
    });
    _onEdit();
  }

  Future<Uint8List?> _loadBytes(String id) async {
    final cached = _bytes[id];
    if (cached != null) return cached;
    try {
      return _bytes[id] = await _api.uploadBytes(id);
    } on ApiException {
      return null;
    }
  }

  /// Compared to decide whether there is anything to save. The account is
  /// tracked separately: it is filled in automatically on open.
  static String _snapshot(DraftSave d) =>
      jsonEncode(d.toJson()..remove('account_id'));

  bool get _hasUnsavedChanges =>
      !_draftsUnsupported &&
      (_accountDirty || _snapshot(_content()) != _savedSnapshot);

  void _onEdit() {
    if (_finished || _conflict || !_hasUnsavedChanges) return;
    _timer?.cancel();
    _timer = Timer(ComposeScreen.autosaveDelay, () => unawaited(_save()));
  }

  void _setStatus(_SaveStatus s) {
    if (mounted) {
      setState(() => _status = s);
    } else {
      _status = s;
    }
  }

  /// Queues a save; saves never overlap, so each uses the latest revision.
  Future<void> _save([DraftSave? content]) {
    _timer?.cancel();
    return _chain = _chain.then((_) => _saveNow(content));
  }

  Future<void> _saveNow(DraftSave? fixed) async {
    if (_finished || _conflict || _draftsUnsupported) return;
    final content = fixed ?? _content();
    final snap = _snapshot(content);
    if (snap == _savedSnapshot && content.accountId == _savedAccountId) return;
    // On the device first: the server, or this app, may go any time.
    if (_offline.active) {
      _keep(content);
      if (_offline.serverDown) {
        _setStatus(_SaveStatus.kept);
        return;
      }
    }
    _setStatus(_SaveStatus.saving);
    try {
      final id = _draftId;
      final Draft d;
      if (id == null) {
        d = await _api.createDraft(content);
      } else {
        try {
          d = await _api.updateDraft(id, _revision ?? 0, content);
        } on NotFoundException {
          // Deleted elsewhere (sent or discarded): keep the text as a new one.
          _draftId = null;
          _revision = null;
          await _saveNow(content);
          return;
        }
      }
      // Record the id even when discarding meanwhile, so it can be deleted.
      _draftId = d.id;
      _revision = d.revision;
      _offline.letters.remove(_letterId);
      if (_finished) return;
      _savedSnapshot = snap;
      _savedAccountId = content.accountId;
      if (content.accountId == _accountId) _accountDirty = false;
      _saveError = null;
      _setStatus(_SaveStatus.saved);
    } on ConflictException {
      _timer?.cancel();
      _offline.letters.remove(_letterId);
      _conflict = true;
      _setStatus(_SaveStatus.none);
    } on NotFoundException catch (e) {
      // POST /drafts itself is missing: the server predates drafts.
      _draftsUnsupported = true;
      _saveError = e;
      _setStatus(_SaveStatus.none);
    } on NetworkException catch (e) {
      _saveError = e;
      _setStatus(_offline.active ? _SaveStatus.kept : _SaveStatus.failed);
    } on ApiException catch (e) {
      _saveError = e;
      _setStatus(_SaveStatus.failed);
    }
  }

  /// Conflict banner: replace the fields with the other device's version.
  Future<void> _loadNewer() async {
    final id = _draftId;
    if (id == null) return _keepAsNew();
    final Draft d;
    try {
      d = await _api.getDraft(id);
    } on NotFoundException {
      return _keepAsNew();
    } on ApiException catch (e) {
      if (mounted) {
        context.toasts.error(describeError(context.l10n, e));
      }
      return;
    }
    if (!mounted) return;
    // _conflict is still true here, so these edits do not trigger saves.
    _to.setItems(d.to);
    _cc.setItems(d.cc);
    _bcc.setItems(d.bcc);
    _subject.text = d.subject;
    _body.text = d.source ?? d.text;
    setState(() {
      _format = BodyFormat.parse(d.format);
      _attachments = [...d.attachments];
      if (d.accountId != null) _accountId = d.accountId;
      _from = d.from;
      _remindDays = d.remindDays;
      _askReceipt = d.askReceipt;
      _trackOpens = d.trackOpens;
      _encrypt = d.encrypt;
      if (d.cc.isNotEmpty || d.bcc.isNotEmpty) _showCc = true;
      _revision = d.revision;
      _savedSnapshot = _snapshot(_content());
      _savedAccountId = d.accountId;
      _accountDirty = false;
      _conflict = false;
      _status = _SaveStatus.saved;
      _loadGeneration++;
    });
  }

  /// Conflict banner: leave the other version alone and save ours as new.
  Future<void> _keepAsNew() {
    setState(() {
      _draftId = null;
      _revision = null;
      _conflict = false;
      _savedSnapshot = '';
    });
    return _save();
  }

  Future<void> _discard() async {
    final l = context.l10n;
    final hadDraft = _draftId != null;
    if (hadDraft || _hasUnsavedChanges) {
      final ok = await showDialog<bool>(
        context: context,
        builder: (c) => AlertDialog(
          title: Text(l.discardDraft),
          content: Text(l.discardDraftConfirm),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(c, false),
              child: Text(l.cancel),
            ),
            FilledButton(
              key: const Key('compose.discard.confirm'),
              onPressed: () => Navigator.pop(c, true),
              child: Text(l.discard),
            ),
          ],
        ),
      );
      if (ok != true || !mounted) return;
    }
    _timer?.cancel();
    _finished = true;
    await _chain; // a save in flight may still create the draft
    final id = _draftId;
    // After a conflict the draft is someone else's newer version: keep it.
    if (id != null && !_conflict) {
      try {
        await _api.deleteDraft(id);
      } on NotFoundException {
        // Already gone.
      } on ApiException catch (e) {
        _finished = false;
        if (mounted) setState(() => _error = describeError(l, e));
        return;
      }
    }
    _offline.letters.remove(_letterId);
    if (!mounted) return;
    final toasts = context.toasts;
    _close();
    if (id != null) {
      toasts.show(l.draftDiscarded);
    }
  }

  bool get _valid =>
      _accountId != null &&
      _to.addresses.isNotEmpty &&
      [_to, _cc, _bcc].every((c) => c.allValid && !c.hasPendingInvalid);

  /// The user was asked about a missing attachment, and it is fine.
  bool _noFileMeant = false;
  bool _asking = false;

  /// Asks when the text speaks of an attachment and there is none.
  Future<bool> _nothingForgotten() async {
    if (_noFileMeant || _attachments.any((a) => !a.inline)) return true;
    final word = speaksOfAttachment(
      _subject.text,
      _body.text,
      signature: _signature,
    );
    if (word == null) return true;
    if (_asking) return false;
    _asking = true;
    final l = context.l10n;
    final send = await showDialog<bool>(
      context: context,
      builder: (c) => AlertDialog(
        key: const Key('compose.forgotten'),
        title: Text(l.forgottenTitle),
        content: Text(l.forgottenBody(word)),
        actions: [
          TextButton(
            key: const Key('compose.forgotten.send'),
            onPressed: () => Navigator.pop(c, true),
            child: Text(l.forgottenSend),
          ),
          FilledButton(
            key: const Key('compose.forgotten.back'),
            onPressed: () => Navigator.pop(c, false),
            child: Text(l.forgottenBack),
          ),
        ],
      ),
    );
    _asking = false;
    return _noFileMeant = send ?? false;
  }

  /// Whether the conversation this answers can go to the archive with it.
  bool get _archivable =>
      widget.draft.thread != null &&
      opsForView(ref.watch(selectedViewProvider)).contains(ThreadOp.archive);

  /// Closes the composer; with [archive], the conversation it was opened
  /// from goes to the archive. What it returns opens the message again, and
  /// then brings the conversation back.
  ComposeOpener _closeFor({required bool archive}) {
    final reopen = composeOpener(context);
    if (!archive) {
      _close();
      return reopen;
    }
    final id = widget.draft.thread!;
    final container = ProviderScope.containerOf(context);
    final api = _api;
    final after = neighbourIn(container, {id});
    final archived = runThreadAction(
      context,
      ref,
      threadIds: [id],
      op: ThreadOp.archive,
      quiet: true,
    );
    if (widget.onClose case final close?) {
      close();
    } else {
      // On phones the conversation is the page below.
      final nav = Navigator.of(context)..popUntil((r) => r.isFirst);
      if (after != null) nav.push(ThreadScreen.route(after));
    }
    Future<void> bringBack() async {
      await archived;
      try {
        await api.threadActions([id], ThreadOp.inbox);
        final view = container.read(selectedViewProvider);
        await container.read(threadListProvider(view).notifier).refresh();
      } on ApiException {
        // It is in the archive.
      }
    }

    return (draft) {
      unawaited(bringBack());
      return reopen(draft);
    };
  }

  /// With [archive], what it answers is archived as soon as it is accepted.
  Future<void> _send({DateTime? at, bool archive = false}) async {
    for (final c in [_to, _cc, _bcc]) {
      c.commitPending();
    }
    if (!_valid) {
      setState(() => _error = context.l10n.composeInvalid);
      return;
    }
    if (_encrypt && (_keyless?.isNotEmpty ?? false)) {
      context.toasts.error(context.l10n.encryptMissing(_keyless!.join(', ')));
      return;
    }
    if (!await _nothingForgotten() || !mounted) return;
    setState(() {
      _sending = true;
      _error = null;
    });
    final l = context.l10n;
    final delay = at == null ? ref.read(undoSendSecsProvider) : null;
    late SendResult result;
    final content = _content();
    final snap = '${content.accountId} $at ${_snapshot(content)}';
    if (_triedAs != null && _triedAs != snap) {
      // No answer came last time, and this is not the same message.
      final old = _letterId;
      _replaces = [..._replaces, old];
      _letterId = newUuid();
      _triedAs = null;
      _offline.letters
        ..open(_letterId)
        ..remove(old)
        ..close(old);
    }
    try {
      if (_offline.active && _offline.serverDown) {
        _timer?.cancel();
        await _chain;
        if (_conflict) return;
        return _sendLater(content, at, archive);
      }
      _timer?.cancel();
      await _chain; // let a save in flight finish (it may create the draft)
      if (_draftId != null && !_conflict) {
        // Final save, then send the draft as saved.
        await _save();
        if (_conflict) return; // the banner explains; nothing was sent
        final err = _saveError;
        if (err != null &&
            (_status == _SaveStatus.failed || _status == _SaveStatus.kept)) {
          throw err;
        }
        _triedAs = snap;
        result = await _api.sendDraft(
          _draftId!,
          delaySecs: delay,
          sendAt: at,
          clientId: _letterId,
          replaces: _replaces,
        );
      } else {
        final out = renderOutgoing(_body.text, _format, _attachments);
        _triedAs = snap;
        result = await _api.send(
          SendRequest(
            accountId: _accountId!,
            from: _from,
            remindDays: _remindDays,
            askReceipt: _askReceipt,
            trackOpens: _trackOpens,
            draftOf: widget.draft.draftOf,
            encrypt: _encrypt,
            to: _to.addresses,
            cc: _cc.addresses,
            bcc: _bcc.addresses,
            subject: _subject.text.trim(),
            text: out.text,
            html: out.html,
            inReplyToMessage: widget.draft.inReplyToMessage,
            attachments: out.attachments,
            format: _format.name,
            source: _format == BodyFormat.plain ? null : _body.text,
          ),
          delaySecs: delay,
          sendAt: at,
          clientId: _letterId,
          replaces: _replaces,
        );
      }
      _finished = true;
      _offline.letters.remove(_letterId);
      if (!mounted) return;
      if (result.outboxId != null) ref.invalidate(outboxProvider);
      final locale = Localizations.localeOf(context).toLanguageTag();
      final sends = ref.read(sendToastsProvider);
      final reopen = _closeFor(archive: archive);
      sends.start(
        result: result,
        reopen: reopen,
        l: l,
        locale: locale,
        scheduled: at != null,
      );
    } on NotFoundException {
      setState(() => _error = l.sendNotSupported);
    } on ConflictException {
      // An earlier version did arrive. Sending once more is then meant.
      _replaces = const [];
      setState(() => _error = l.earlierVersionSent);
    } on NetworkException catch (e) {
      if (_offline.active && mounted) {
        return _sendLater(content, at, archive);
      }
      if (mounted) setState(() => _error = describeError(l, e));
    } on ApiException catch (e) {
      setState(() => _error = describeError(l, e));
    } finally {
      if (mounted) setState(() => _sending = false);
    }
  }

  /// The server is away: the message waits on this device.
  void _sendLater(DraftSave content, DateTime? at, bool archive) {
    if (!mounted) return;
    _finished = true;
    _keep(content, send: true, at: at);
    final l = context.l10n;
    final sends = ref.read(sendToastsProvider);
    final reopen = _closeFor(archive: archive);
    sends.waiting(_letterId, reopen: reopen, l: l);
  }

  Future<void> _schedule() async {
    final at = await pickScheduleTime(context);
    if (at == null || !mounted) return;
    if (!at.isAfter(DateTime.now())) {
      setState(() => _error = context.l10n.scheduleInPast);
      return;
    }
    await _send(at: at);
  }

  /// Matching contact groups first, then people.
  Future<List<Contact>> _suggest(String q) async {
    // It may fail before it is waited for, which is no reason to miss the groups.
    final people = ref
        .read(apiProvider)
        .suggestContacts(q)
        .onError<ApiException>((_, _) => const []);
    List<ContactGroup> groups;
    try {
      groups = await ref.read(contactGroupsProvider.future);
    } on Exception {
      groups = const [];
    }
    return [
      for (final g in groups)
        if (g.members.isNotEmpty && g.matches(q)) g.asSuggestion,
      ...await people,
    ];
  }

  Future<void> _draftWithAi() async {
    final text = await draftWithAi(
      context,
      ref,
      messageId: widget.draft.isForward ? null : widget.draft.inReplyToMessage,
      to: _to.addresses.firstOrNull,
    );
    if (text != null && mounted) _insert(writtenText(text, _format));
  }

  Future<void> _insertSaved() async {
    final picked = await pickSavedText(context);
    if (picked == null || !mounted) return;
    final text = await fillSavedText(context, picked);
    if (text == null || !mounted) return;
    final account = _account;
    String fill(String s) => account == null
        ? s
        : fillSignature(
            s,
            account: account,
            userName: ref.read(currentUserProvider)?.displayName ?? '',
            locale: Localizations.localeOf(context).toLanguageTag(),
          );
    if (_subject.text.trim().isEmpty) _subject.text = fill(text.subject);
    final body = fill(text.text);
    _insert(_format == BodyFormat.html ? markdownToHtml(body) : body);
  }

  void _insert(String insert) {
    final now = _body.value;
    // Where the user was typing, else above the quote.
    final at = now.selection.isValid ? now.selection.start : 0;
    _body.value = TextEditingValue(
      text: now.text.replaceRange(at, at, insert),
      selection: TextSelection.collapsed(offset: at + insert.length),
    );
  }

  Future<void> _hideContact(Contact c) async {
    try {
      await ref.read(apiProvider).hideContact(c.email);
    } on ApiException {
      // Only a suggestion; nothing to tell the user.
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    _api = ref.watch(apiProvider);
    final helpers = [
      // What is encrypted is not for an AI service to read.
      if (!_encrypt && !widget.draft.secret && ref.watch(aiProvider) != null)
        OutlinedButton.icon(
          key: const Key('compose.ai'),
          icon: const Icon(Icons.auto_awesome_outlined),
          label: Text(l.aiDraft),
          onPressed: _sending ? null : _draftWithAi,
        ),
      if (ref.watch(savedTextsProvider).isNotEmpty)
        OutlinedButton.icon(
          key: const Key('compose.texts'),
          icon: const Icon(Icons.short_text),
          label: Text(l.savedTexts),
          onPressed: _sending ? null : _insertSaved,
        ),
      MenuAnchor(
        menuChildren: [
          for (final d in [null, 1, 2, 3, 7, 14])
            MenuItemButton(
              key: Key('compose.remind.${d ?? 'off'}'),
              leadingIcon: Icon(d == _remindDays ? Icons.check : null),
              onPressed: () {
                setState(() => _remindDays = d);
                _onEdit();
              },
              child: Text(d == null ? l.remindOff : l.remindIfNoAnswer(d)),
            ),
        ],
        builder: (context, menu, _) => OutlinedButton.icon(
          key: const Key('compose.remind'),
          icon: Icon(
            _remindDays == null
                ? Icons.notification_add_outlined
                : Icons.notifications_active_outlined,
          ),
          label: Text(
            _remindDays == null ? l.remindMe : l.remindIfNoAnswer(_remindDays!),
          ),
          onPressed: _sending
              ? null
              : () => menu.isOpen ? menu.close() : menu.open(),
        ),
      ),
      OutlinedButton.icon(
        key: const Key('compose.receipt'),
        icon: Icon(
          _askReceipt ? Icons.mark_email_read : Icons.mark_email_read_outlined,
        ),
        label: Text(_askReceipt ? l.receiptWillAsk : l.receiptAsk),
        onPressed: _sending
            ? null
            : () {
                setState(() => _askReceipt = !_askReceipt);
                _onEdit();
              },
      ),
      if (_trackOpens ||
          !_encrypt && (ref.watch(currentUserProvider)?.canTrackOpens ?? false))
        OutlinedButton.icon(
          key: const Key('compose.track'),
          icon: Icon(
            _trackOpens ? Icons.visibility : Icons.visibility_outlined,
          ),
          label: Text(_trackOpens ? l.trackOn : l.trackAsk),
          onPressed: _sending
              ? null
              : () {
                  setState(() => _trackOpens = !_trackOpens);
                  if (_trackOpens) context.toasts.show(l.trackHow);
                  _onEdit();
                },
        ),
      // For those who have set it up.
      if (!_encrypt &&
          (ref.watch(pgpKeysProvider).value ?? const []).isNotEmpty)
        OutlinedButton.icon(
          key: const Key('compose.encrypt'),
          icon: const Icon(Icons.lock_open),
          label: Text(l.encrypt),
          onPressed: _sending ? null : () => _setEncrypt(true),
        ),
    ];
    ref.listen(liveEventsProvider.select((s) => s.connected), (_, up) {
      if (up && _status == _SaveStatus.kept && !_sending) unawaited(_save());
    });
    final accounts = ref.watch(accountsProvider).value ?? const <Account>[];
    if (_accountId == null && accounts.isNotEmpty) {
      _accountId = accounts.first.id;
    }
    if (_accountId != null &&
        accounts.isNotEmpty &&
        !accounts.any((a) => a.id == _accountId)) {
      _accountId = accounts.first.id;
    }
    // Taken off the account since.
    if (_from != null &&
        accounts.any((a) => a.id == _accountId && !a.aliases.contains(_from))) {
      _from = null;
    }
    // The accounts have only now arrived, or another one was picked.
    if (_signs && _signedFor != (_accountId, _from, _format)) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted && !_finished) _sign();
      });
    }

    final status = _status == _SaveStatus.none
        ? null
        : Padding(
            padding: const EdgeInsets.symmetric(horizontal: 8),
            child: Text(
              switch (_status) {
                _SaveStatus.saving => l.draftSaving,
                _SaveStatus.failed => l.draftSaveFailed,
                _SaveStatus.kept => l.draftKept,
                _ => l.draftSaved,
              },
              key: const Key('compose.saveStatus'),
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
              style: Theme.of(context).textTheme.labelMedium?.copyWith(
                color: _status == _SaveStatus.failed
                    ? Theme.of(context).colorScheme.error
                    : Theme.of(context).colorScheme.onSurfaceVariant,
              ),
            ),
          );
    final discard = MotionIconButton(
      key: const Key('compose.discard'),
      tooltip: l.discardDraft,
      onPressed: _sending ? null : _discard,
      icon: Icons.delete_outline,
    );
    final schedule = MotionIconButton(
      key: const Key('compose.schedule'),
      tooltip: l.scheduleSend,
      onPressed: _sending || !_valid ? null : _schedule,
      icon: Icons.schedule_send_outlined,
    );
    final archivable = _archivable;
    final ready = !_sending && _valid;
    // A phone's bar has room for one button besides "Send".
    final more = !archivable
        ? [schedule]
        : widget.embedded || MediaQuery.sizeOf(context).width >= 480
        ? [
            MotionIconButton(
              key: const Key('compose.sendArchive'),
              tooltip: l.sendArchive,
              onPressed: ready ? () => _send(archive: true) : null,
              icon: Icons.archive_outlined,
            ),
            schedule,
          ]
        : [
            PopupMenuButton<VoidCallback>(
              key: const Key('compose.more'),
              tooltip: l.sendMore,
              enabled: ready,
              onSelected: (f) => f(),
              itemBuilder: (_) => [
                PopupMenuItem(
                  key: const Key('compose.sendArchive'),
                  value: () => _send(archive: true),
                  child: ListTile(
                    leading: const Icon(Icons.archive_outlined),
                    title: Text(l.sendArchive),
                  ),
                ),
                PopupMenuItem(
                  key: const Key('compose.schedule'),
                  value: _schedule,
                  child: ListTile(
                    leading: const Icon(Icons.schedule_send_outlined),
                    title: Text(l.scheduleSend),
                  ),
                ),
              ],
            ),
          ];
    final send = HoverSpring(
      enabled: !_sending && _valid,
      builder: (context, t) => FilledButton.icon(
        key: const Key('compose.send'),
        onPressed: _sending || !_valid ? null : () => _send(),
        icon: _sending
            ? const SizedBox.square(
                dimension: 18,
                child: CircularProgressIndicator(strokeWidth: 2),
              )
            : MotionIcon(Icons.send, t: t),
        label: Text(l.send),
      ),
    );

    return CallbackShortcuts(
      bindings: {
        const SingleActivator(LogicalKeyboardKey.enter, control: true): () {
          if (!_sending) _send();
        },
      },
      child: Scaffold(
        appBar: widget.embedded
            ? null
            : AppBar(
                title: Text(
                  widget.draft.isForward
                      ? l.forward
                      : widget.draft.inReplyToMessage != null
                      ? l.reply
                      : l.compose,
                ),
                actions: [
                  // With large text, what was saved gives way, not "Send".
                  ConstrainedBox(
                    constraints: BoxConstraints(
                      maxWidth:
                          MediaQuery.sizeOf(context).width - kToolbarHeight,
                    ),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        if (status != null) Flexible(child: status),
                        discard,
                        ...more,
                        Padding(
                          padding: const EdgeInsets.only(right: 12),
                          child: send,
                        ),
                      ],
                    ),
                  ),
                ],
              ),
        body: _withBottomBar(
          bottom: widget.embedded
              ? Row(
                  children: [
                    send,
                    ...more,
                    Expanded(
                      child: Align(
                        alignment: AlignmentDirectional.centerEnd,
                        child: status,
                      ),
                    ),
                    discard,
                  ],
                )
              : null,
          child: PageColumn(
            maxWidth: 900,
            child: ListView(
              padding: const EdgeInsets.all(16),
              children: [
                if (_conflict) ...[
                  MaterialBanner(
                    key: const Key('compose.conflict'),
                    padding: const EdgeInsets.all(12),
                    leading: const Icon(Icons.sync_problem_outlined),
                    content: Text(l.draftConflict),
                    actions: [
                      TextButton(
                        key: const Key('compose.conflict.load'),
                        onPressed: _loadNewer,
                        child: Text(l.draftLoadNewer),
                      ),
                      TextButton(
                        key: const Key('compose.conflict.keep'),
                        onPressed: _keepAsNew,
                        child: Text(l.draftKeepAsNew),
                      ),
                    ],
                  ),
                  const SizedBox(height: 12),
                ],
                if (accounts.isEmpty)
                  Text(
                    l.composeNoAccounts,
                    style: TextStyle(
                      color: Theme.of(context).colorScheme.error,
                    ),
                  )
                else
                  // A newer draft may change the account: rebuild the menu.
                  KeyedSubtree(
                    key: ValueKey((
                      _loadGeneration,
                      [
                        for (final a in accounts)
                          '${a.id}${a.aliases}${a.aliasNames}',
                      ].join(),
                    )),
                    child: DropdownButtonFormField<(String, String?)>(
                      key: const Key('compose.from'),
                      initialValue: (_accountId!, _from),
                      isExpanded: true,
                      decoration: InputDecoration(labelText: l.fromLabel),
                      itemHeight: null,
                      items: [
                        for (final a in accounts)
                          for (final alias in [null, ...a.aliases])
                            DropdownMenuItem(
                              value: (a.id, alias),
                              child: _FromAddress(a, alias),
                            ),
                      ],
                      selectedItemBuilder: (_) => [
                        for (final a in accounts)
                          for (final alias in [null, ...a.aliases])
                            Text(
                              a.nameOf(alias).isEmpty
                                  ? alias ?? a.email
                                  : '${a.nameOf(alias)} <${alias ?? a.email}>',
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                            ),
                      ],
                      onChanged: (v) {
                        if (v == null) return;
                        setState(() {
                          _accountId = v.$1;
                          _from = v.$2;
                        });
                        _accountDirty = true;
                        _onEdit();
                      },
                    ),
                  ),
                const SizedBox(height: 12),
                RecipientField(
                  key: const Key('compose.to'),
                  autofocus: widget.draft.to.isEmpty,
                  suggest: _suggest,
                  onHide: _hideContact,
                  controller: _to,
                  label: l.toLabel,
                  trailing: _showCc
                      ? null
                      : TextButton(
                          onPressed: () => setState(() => _showCc = true),
                          child: Text(l.ccBccToggle),
                        ),
                ),
                if (_showCc) ...[
                  const SizedBox(height: 12),
                  RecipientField(
                    key: const Key('compose.cc'),
                    suggest: _suggest,
                    onHide: _hideContact,
                    controller: _cc,
                    label: l.ccLabel,
                  ),
                  const SizedBox(height: 12),
                  RecipientField(
                    key: const Key('compose.bcc'),
                    suggest: _suggest,
                    onHide: _hideContact,
                    controller: _bcc,
                    label: l.bccLabel,
                  ),
                ],
                if (_encrypt) ...[
                  const SizedBox(height: 12),
                  EncryptBar(
                    missing: _keyless,
                    failed: _keysFailed,
                    onAddKey: _addKeyOf,
                    onOff: () => _setEncrypt(false),
                  ),
                ],
                const SizedBox(height: 12),
                TextField(
                  key: const Key('compose.subject'),
                  controller: _subject,
                  decoration: InputDecoration(labelText: l.subjectLabel),
                ),
                const SizedBox(height: 12),
                if (helpers.isNotEmpty)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 8),
                    child: Wrap(spacing: 8, runSpacing: 8, children: helpers),
                  ),
                BodyEditor(
                  controller: _body,
                  onTap: _onBodyTap,
                  format: _format,
                  onFormat: (f) {
                    setState(() => _format = f);
                    _onEdit();
                  },
                  attachments: _attachments,
                  uploading: _uploading,
                  onAddFiles: _addFiles,
                  onFilesArrived: (f) => _ingest(f, inlineImages: true),
                  onRemove: _removeAttachment,
                  loadBytes: _loadBytes,
                  hint: l.bodyHint,
                  minLines: widget.embedded ? 8 : 12,
                ),
                if (_error != null) ...[
                  const SizedBox(height: 12),
                  Text(
                    _error!,
                    key: const Key('compose.error'),
                    style: TextStyle(
                      color: Theme.of(context).colorScheme.error,
                    ),
                  ),
                ],
              ],
            ),
          ),
        ),
      ),
    );
  }

  /// The form above an optional action bar (compose windows).
  Widget _withBottomBar({required Widget child, Widget? bottom}) {
    if (bottom == null) return child;
    return Column(
      children: [
        Expanded(child: child),
        Material(
          color: Theme.of(context).colorScheme.surfaceContainerLow,
          child: Padding(
            padding: const EdgeInsets.fromLTRB(12, 8, 8, 8),
            child: bottom,
          ),
        ),
      ],
    );
  }
}

/// An address to write from: the name, and the address below it. The further
/// ones of an account are indented under its main one.
class _FromAddress extends StatelessWidget {
  const _FromAddress(this.account, this.alias);
  final Account account;
  final String? alias;

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    final name = account.nameOf(alias);
    final address = alias ?? account.email;
    return Padding(
      padding: EdgeInsetsDirectional.only(
        start: alias == null ? 0 : 16,
        top: 8,
        bottom: 8,
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            name.isEmpty ? address : name,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
          if (name.isNotEmpty)
            Text(
              '<$address>',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: t.textTheme.bodyMedium?.copyWith(
                color: t.colorScheme.onSurfaceVariant,
              ),
            ),
        ],
      ),
    );
  }
}
