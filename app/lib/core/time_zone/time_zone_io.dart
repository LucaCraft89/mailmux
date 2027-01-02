import 'dart:io';

import 'package:flutter/services.dart';

Future<String?> timeZoneName() async {
  if (Platform.isAndroid) {
    try {
      return await const MethodChannel('mailmux/time_zone')
          .invokeMethod<String>('name');
    } on MissingPluginException {
      return null;
    }
  }
  if (Platform.isLinux) return linuxTimeZone();
  // Windows has names of its own.
  return null;
}

/// From `TZ`, or else from where `/etc/localtime` leads.
String? linuxTimeZone({String? tz, String file = '/etc/localtime'}) {
  final set = tz ?? Platform.environment['TZ'] ?? '';
  if (set.isNotEmpty) return set.startsWith(':') ? set.substring(1) : set;
  try {
    final to = Link(file).resolveSymbolicLinksSync();
    final at = to.indexOf('/zoneinfo/');
    return at < 0 ? null : to.substring(at + 10);
  } on FileSystemException {
    return null;
  }
}
