import 'dart:js_interop';

@JS('Intl.DateTimeFormat')
extension type _Format._(JSObject _) implements JSObject {
  external _Format();
  external _Options resolvedOptions();
}

extension type _Options._(JSObject _) implements JSObject {
  external String? get timeZone;
}

Future<String?> timeZoneName() async => _Format().resolvedOptions().timeZone;
