# Mailmux app

Flutter client for Mailmux (Android, Windows, web) talking to the server's
HTTP API (`docs/API.md`). The web build is served by the server itself.

## Requirements

- Flutter stable (tested with 3.50 / Dart 3.14). Material lives in
  `package:material_ui` in this Flutter version.
- Android: Android SDK + an emulator or device (API 21+).
- Windows: Visual Studio 2022 with "Desktop development with C++" and the
  WebView2 runtime (preinstalled on Windows 10/11).

```sh
cd app
flutter pub get          # also generates lib/l10n/gen (gen-l10n)
flutter analyze
flutter test
```

## Web

```sh
flutter build web --release --no-web-resources-cdn
```

`--no-web-resources-cdn` bundles CanvasKit, and the app ships its own font
(Inter, OFL) so nothing is fetched from gstatic: the server's CSP only allows
`'self'`. Serve it with the server:

```sh
MAILMUX_WEB_DIR=$PWD/build/web ./target/debug/mailmux serve
```

On web the server URL defaults to the page's own origin. For development
against a running server use `flutter run -d chrome` and enter the server URL
on the login screen (the server must allow the dev origin via
`MAILMUX_CORS_ORIGINS`, or serve the built app as above).

## Android

```sh
flutter run -d <device>            # debug
flutter build apk --release        # or: flutter build appbundle
```

Release builds only allow HTTPS servers (Android blocks cleartext by default).

## Windows

```sh
flutter run -d windows
flutter build windows --release    # output: build/windows/x64/runner/Release
```

## Structure

```
lib/
  app.dart, main.dart          MaterialApp, theme, l10n, AuthGate
  core/api/                    models (fromJson per docs/API.md), typed errors, MailmuxApi
  core/sse/                    SSE client: EventSource (web) / streamed http (native)
  core/storage/                token + server URL storage (secure storage / localStorage)
  core/files/, core/platform/  downloads and platform info (conditional imports)
  features/auth                login (+TOTP), first-run setup
  features/shell               adaptive layout (drawer / rail / phone)
  features/mail                thread list, thread view, safe HTML view
  features/compose             composer with recipient chips
  features/accounts            account list, add IMAP (presets, cert pinning), Gmail OAuth
  features/settings            theme, sessions, TOTP enrolment, logout
  features/admin               users, Google OAuth client
  features/live                /events subscription, reconnect, banners
  l10n/                        app_en.arb, app_it.arb
```

## Design notes

- **State**: Riverpod 3 (no code generation). Compile-safe providers, easy
  overrides in tests (HTTP client, credential store, SSE client).
- **HTTP**: `package:http` (small, works on all platforms, `MockClient` for tests).
- **Credentials**: `flutter_secure_storage` on Android/Windows. On web the
  token is in `localStorage`: the browser has no store that page script cannot
  read, so its safety rests on the origin being free of XSS (strict CSP from
  the server, mail HTML only inside a sandboxed iframe). Sessions can be
  revoked from Settings.
- **HTML mail**: server-sanitised HTML is wrapped in a document with a
  restrictive CSP and rendered in `<iframe sandbox="" srcdoc>` on web
  (`HtmlElementView`) and in `flutter_inappwebview` with JavaScript and network
  loads disabled on Android/Windows (one package covers both platforms and
  exposes `javaScriptEnabled: false` on WebView2). Elsewhere the plain-text
  part is shown. Links in the web iframe are not clickable (no
  `allow-popups`); on native they open in the system browser.
- **Live updates**: `GET /events?access_token=`; `changed` refetches visible
  lists, `server_going_down` shows a banner, reconnect uses exponential
  backoff and shows "server unreachable" after repeated failures. Native
  clients also treat the server's keep-alive comments as a heartbeat.
- **Theme**: `ThemeSettings` (seed colour, light/dark/system, density,
  Expressive on/off) is a versioned JSON document in `shared_preferences`,
  shaped to sync to the server later.
