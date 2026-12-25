import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'speaker_io.dart' if (dart.library.js_interop) 'speaker_web.dart';

/// Nothing on this device can read in the language asked for.
class NoVoice implements Exception {
  const NoVoice();
}

/// Reads text aloud with a voice of the device. A voice that would send the
/// text to a service on the internet is never used.
abstract interface class Speaker {
  /// Ends when [text] was spoken, or when [stop] cut it off.
  /// Throws [NoVoice] when it can't be read.
  Future<void> speak(String text, String language);

  Future<void> stop();
}

/// Null where the app has no way to speak.
final speakerProvider = Provider<Speaker?>((_) => createSpeaker());
