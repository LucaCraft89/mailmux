import 'package:flutter/services.dart';
import 'package:flutter_localizations/flutter_localizations.dart'
    show GlobalWidgetsLocalizations;
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'features/auth/app_request_host.dart';
import 'features/auth/login_screen.dart';
import 'features/auth/session_controller.dart';
import 'features/auth/setup_screen.dart';
import 'features/auth/unreachable_screen.dart';
import 'core/device_color/device_color.dart';
import 'core/home_widget/home_widget.dart';
import 'core/sso/sso.dart';
import 'core/toast/toast.dart';
import 'core/toast/toast_host.dart';
import 'features/compose/file_intake.dart';
import 'features/live/live_events.dart';
import 'features/lock/app_lock.dart';
import 'features/settings/agents_screen.dart';
import 'features/mail/notice_opener.dart';
import 'features/shell/home_shell.dart';
import 'features/theme/app_fonts.dart';
import 'features/theme/own_files.dart';
import 'features/theme/theme_controller.dart';
import 'features/theme/theme_settings.dart';
import 'l10n/l10n.dart';
import 'core/widgets/loading.dart';

/// Riverpod's automatic retry is off: errors are shown with a Retry button,
/// and a 401 must not be retried in a loop.
Duration? noRetry(int retryCount, Object error) => null;

class MailmuxApp extends ConsumerWidget {
  const MailmuxApp({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = withDeviceColor(
      ref.watch(themeSettingsProvider),
      ref.watch(deviceColorProvider).value,
    );
    final google = ref.watch(googleSansProvider).value != null;
    final font =
        ref.watch(ownFontProvider).value ?? (google ? GoogleSans.family : null);
    final code = google ? GoogleSans.codeFamily : null;
    return AppLockBack(
      child: MaterialApp(
        onGenerateTitle: (c) => c.l10n.appTitle,
        debugShowCheckedModeBanner: false,
        theme: buildTheme(theme, Brightness.light, font: font, codeFont: code),
        darkTheme: buildTheme(
          theme,
          Brightness.dark,
          font: font,
          codeFont: code,
        ),
        themeMode: theme.themeMode,
        localizationsDelegates: const [
          AppLocalizations.delegate,
          GlobalMaterialLocalizations.delegate,
          GlobalWidgetsLocalizations.delegate,
        ],
        supportedLocales: AppLocalizations.supportedLocales,
        builder: (context, child) => _TextSize(
          factor: theme.textSize.factor,
          child: AnnotatedRegion<SystemUiOverlayStyle>(
            value: _systemBars(
              Theme.of(context).brightness,
              // The three buttons take more room than the gesture bar.
              buttons: MediaQuery.viewPaddingOf(context).bottom > 40,
            ),
            child: AppLockGate(
              child: ToastHost(child: FileIntake.wrap(child!)),
            ),
          ),
        ),
        home: const AuthGate(),
      ),
    );
  }
}

/// Android's status and navigation bars show the app behind them.
SystemUiOverlayStyle _systemBars(Brightness theme, {required bool buttons}) {
  final icons = theme == Brightness.dark ? Brightness.light : Brightness.dark;
  return SystemUiOverlayStyle(
    statusBarColor: Colors.transparent,
    statusBarIconBrightness: icons,
    statusBarBrightness: theme,
    systemNavigationBarColor: Colors.transparent,
    systemNavigationBarIconBrightness: icons,
    // A veil behind the three buttons. Some phones also put one, a light one,
    // behind the gesture bar.
    systemNavigationBarContrastEnforced: buttons,
  );
}

/// Scales text on top of the device's own setting.
class _TextSize extends StatelessWidget {
  const _TextSize({required this.factor, required this.child});
  final double factor;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final device = MediaQuery.textScalerOf(context);
    return MediaQuery(
      data: MediaQuery.of(context).copyWith(
        // Read at a body size; larger text may scale a little less there.
        textScaler: factor == 1
            ? device
            : TextScaler.linear(device.scale(14) / 14 * factor),
      ),
      child: child,
    );
  }
}

/// Picks the root screen from the session phase.
class AuthGate extends ConsumerWidget {
  const AuthGate({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final phase = ref.watch(sessionProvider.select((s) => s.phase));
    if (phase == SessionPhase.loggedIn) ref.watch(liveEventsProvider);
    ref.listen(sessionProvider.select((s) => s.phase), (_, now) {
      if (now == SessionPhase.loggedOut || now == SessionPhase.needsServer) {
        ref.read(homeWidgetProvider)?.clear();
      }
    });
    ref.listen(ssoOutcomeProvider, (_, o) {
      // Failed sign-ins show on the login screen instead.
      if (o == null || ref.read(sessionProvider).token == null) return;
      final l = context.l10n;
      switch (o) {
        case SsoOutcome.linked:
          context.toasts.show(l.ssoLinked, tone: ToastTone.success);
        case SsoOutcome.taken:
          context.toasts.error(l.ssoTaken);
        case SsoOutcome.unlinked || SsoOutcome.failed:
          context.toasts.error(l.ssoFailed);
      }
    });
    final child = switch (phase) {
      SessionPhase.loading => const Scaffold(body: Loading()),
      SessionPhase.needsServer => const LoginScreen(askServer: true),
      SessionPhase.unreachable => const UnreachableScreen(),
      SessionPhase.needsSetup => const SetupScreen(),
      SessionPhase.loggedOut => const LoginScreen(),
      SessionPhase.loggedIn => const AppRequestHost(
        child: AssistantRequestHost(child: NoticeOpener(child: HomeShell())),
      ),
    };
    return AnimatedSwitcher(
      duration: const Duration(milliseconds: 250),
      child: KeyedSubtree(key: ValueKey(phase), child: child),
    );
  }
}
