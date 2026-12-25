import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'speaker.dart';
import 'spoken_text.dart';

/// What is being read: piece [at] of [pieces] of the message [id].
@immutable
class Reading {
  const Reading({
    required this.id,
    required this.pieces,
    required this.language,
    this.at = 0,
    this.paused = false,
  });
  final String id;
  final List<String> pieces;
  final String language;
  final int at;
  final bool paused;

  Reading _with({int? at, bool? paused}) => Reading(
    id: id,
    pieces: pieces,
    language: language,
    at: at ?? this.at,
    paused: paused ?? this.paused,
  );
}

/// Reads one message at a time.
final readAloudProvider = NotifierProvider<ReadAloud, Reading?>(ReadAloud.new);

class ReadAloud extends Notifier<Reading?> {
  /// Each start, skip or stop ends the run before it.
  int _run = 0;

  @override
  Reading? build() {
    final speaker = ref.watch(speakerProvider);
    ref.onDispose(() {
      _run++;
      speaker?.stop().ignore();
    });
    return null;
  }

  /// Ends when all is read or something else happens.
  /// Throws [NoVoice] when nothing can read it.
  Future<void> start(String id, String text, {required String language}) async {
    final pieces = spokenPieces(text);
    if (pieces.isEmpty) return;
    state = Reading(
      id: id,
      pieces: pieces,
      language: guessLanguage(pieces.join(' '), otherwise: language),
    );
    await _go();
  }

  Future<void> _go() async {
    final speaker = ref.read(speakerProvider);
    if (speaker == null) return;
    final run = ++_run;
    try {
      await speaker.stop();
      while (run == _run) {
        final now = state!;
        await speaker.speak(now.pieces[now.at], now.language);
        if (run != _run) return;
        if (now.at + 1 == now.pieces.length) {
          state = null;
          return;
        }
        state = now._with(at: now.at + 1);
      }
    } catch (_) {
      if (run != _run) return;
      state = null;
      rethrow;
    }
  }

  Future<void> pause() async {
    _run++;
    state = state?._with(paused: true);
    await ref.read(speakerProvider)?.stop();
  }

  Future<void> resume() => skip(0);

  /// Goes [by] pieces on, or back.
  Future<void> skip(int by) async {
    final now = state;
    if (now == null) return;
    state = now._with(
      at: (now.at + by).clamp(0, now.pieces.length - 1),
      paused: false,
    );
    await _go();
  }

  Future<void> stop() async {
    if (!ref.mounted) return;
    _run++;
    state = null;
    await ref.read(speakerProvider)?.stop();
  }
}
