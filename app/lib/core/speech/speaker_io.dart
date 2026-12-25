import 'dart:convert';
import 'dart:io';

import 'package:flutter/services.dart';

import 'speaker.dart';

Speaker? createSpeaker() => Platform.isAndroid
    ? const _AndroidSpeaker()
    : Platform.isLinux || Platform.isWindows
    ? _ProgramSpeaker()
    : null;

class _AndroidSpeaker implements Speaker {
  const _AndroidSpeaker();
  static const _channel = MethodChannel('mailmux/speech');

  @override
  Future<void> speak(String text, String language) async {
    try {
      await _channel.invokeMethod<void>('speak', {
        'text': text,
        'language': language,
      });
    } on PlatformException {
      throw const NoVoice();
    }
  }

  @override
  Future<void> stop() => _channel.invokeMethod<void>('stop');
}

/// Speech Dispatcher on Linux, the voices of Windows there. The text goes
/// through stdin: arguments are visible to other users of the computer.
class _ProgramSpeaker implements Speaker {
  Process? _process;

  static const _windows = r'''
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Speech
$in = New-Object IO.StreamReader([Console]::OpenStandardInput(), [Text.Encoding]::UTF8)
$text = $in.ReadToEnd()
$voice = New-Object System.Speech.Synthesis.SpeechSynthesizer
$match = $voice.GetInstalledVoices() | Where-Object { $_.Enabled -and $_.VoiceInfo.Culture.TwoLetterISOLanguageName -eq '@' } | Select-Object -First 1
if ($match) { $voice.SelectVoice($match.VoiceInfo.Name) }
$voice.Speak($text)
''';

  @override
  Future<void> speak(String text, String language) async {
    await stop();
    final Process process;
    try {
      process = Platform.isWindows
          ? await Process.start('powershell.exe', [
              '-NoProfile',
              '-NonInteractive',
              '-Command',
              _windows.replaceFirst('@', language),
            ])
          : await Process.start('spd-say', ['-w', '-e', '-l', language]);
    } on ProcessException {
      throw const NoVoice();
    }
    _process = process;
    process.stdout.drain<void>().ignore();
    process.stderr.drain<void>().ignore();
    // One line is one message to Speech Dispatcher, and `!-!` a command.
    process.stdin.add(
      utf8.encode('${text.replaceAll('\n', ' ').replaceAll('!-!', ' ')}\n'),
    );
    process.stdin.close().ignore();
    final code = await process.exitCode;
    if (_process != process) return; // Stopped.
    _process = null;
    if (code != 0) throw const NoVoice();
  }

  @override
  Future<void> stop() async {
    final process = _process;
    if (process == null) return;
    _process = null;
    process.kill();
    if (Platform.isLinux) {
      // The service would finish what it was given.
      try {
        await Process.run('spd-say', ['-S']);
      } on ProcessException {
        // It was there a moment ago.
      }
    }
  }
}
