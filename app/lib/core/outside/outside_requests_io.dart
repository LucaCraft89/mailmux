import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import 'outside_request.dart';

OutsideRequests? outsideRequests() =>
    Platform.isAndroid || Platform.isLinux ? DeviceOutsideRequests() : null;

/// Android: `OutsideActivity.kt`. Linux: `my_application.cc`, which has only
/// links.
class DeviceOutsideRequests implements OutsideRequests {
  static const _channel = MethodChannel('mailmux/outside');

  @override
  void listen(VoidCallback? f) =>
      _channel.setMethodCallHandler(f == null ? null : (call) async => f());

  @override
  Future<OutsideRequest?> take() async {
    final m = await _channel.invokeMapMethod<String, Object?>('take');
    if (m == null) return null;
    final link = m['mailto'] as String?;
    final asked = (link == null ? null : OutsideRequest.parse(link));
    List<String> list(String key) => [
      for (final x in m[key] as List? ?? const [])
        if (x is String) x,
    ];
    final subject = OutsideRequest.singleLine(m['subject'] as String? ?? '');
    final text = m['text'] as String? ?? '';
    return OutsideRequest(
      to: [...?asked?.to, ...list('to')],
      cc: [...?asked?.cc, ...list('cc')],
      bcc: [...?asked?.bcc, ...list('bcc')],
      subject: subject.isEmpty ? asked?.subject ?? '' : subject,
      text: text.isEmpty ? asked?.text ?? '' : text,
      files: [
        for (final f in m['files'] as List? ?? const []) await _read(f as Map),
      ],
    );
  }

  Future<OutsideFile> _read(Map<Object?, Object?> f) async {
    Uint8List? bytes;
    if (f['path'] case final String path) {
      final file = File(path);
      try {
        bytes = await file.readAsBytes();
        await file.delete();
      } on FileSystemException catch (e) {
        debugPrint('shared file: $e');
      }
    }
    return (
      name: f['name'] as String? ?? '',
      type: f['type'] as String? ?? 'application/octet-stream',
      bytes: bytes,
    );
  }
}
