import 'platform_info_io.dart'
    if (dart.library.js_interop) 'platform_info_web.dart'
    as impl;

/// The origin the web app was served from (the server serves the app in
/// production), or null on native platforms.
String? defaultServerUrl() => impl.defaultServerUrl();

/// Name shown in the sessions list, e.g. "Mailmux on Windows".
String deviceName() => impl.deviceName();

/// How the name of the published file for this device ends, or null.
String? appFile() => impl.appFile();
