import 'dart:async';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';

import 'package:web/web.dart' as web;

import 'speaker.dart';

Speaker? createSpeaker() =>
    globalContext.has('speechSynthesis') ? _WebSpeaker() : null;

class _WebSpeaker implements Speaker {
  Completer<void>? _done;

  /// Browsers load the list of voices when first asked.
  Future<List<web.SpeechSynthesisVoice>> _voices() async {
    final synth = web.window.speechSynthesis;
    for (var i = 0; i < 15; i++) {
      final all = synth.getVoices().toDart;
      if (all.isNotEmpty) return all;
      await Future<void>.delayed(const Duration(milliseconds: 100));
    }
    return const [];
  }

  @override
  Future<void> speak(String text, String language) async {
    await stop();
    final done = _done = Completer<void>();
    // Others, such as the Google voices of Chrome, send the text away.
    final own = [
      for (final v in await _voices())
        if (v.localService) v,
    ];
    if (done.isCompleted) return;
    bool speaks(web.SpeechSynthesisVoice v) =>
        v.lang.toLowerCase().split(RegExp('[-_]')).first == language;
    final voice =
        own.where((v) => speaks(v) && v.default_).firstOrNull ??
        own.where(speaks).firstOrNull ??
        own.where((v) => v.default_).firstOrNull ??
        own.firstOrNull;
    if (voice == null) {
      _done = null;
      throw const NoVoice();
    }
    final say = web.SpeechSynthesisUtterance(text)
      ..voice = voice
      ..lang = voice.lang;
    say.onend = (web.Event _) {
      if (!done.isCompleted) done.complete();
    }.toJS;
    say.onerror = (web.Event _) {
      if (!done.isCompleted) done.completeError(const NoVoice());
    }.toJS;
    web.window.speechSynthesis.speak(say);
    await done.future;
  }

  @override
  Future<void> stop() async {
    final done = _done;
    _done = null;
    if (done != null && !done.isCompleted) done.complete();
    web.window.speechSynthesis.cancel();
  }
}
