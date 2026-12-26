import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../core/api/api_error.dart';
import '../../core/api/models.dart';
import '../../core/brand.dart';
import '../../core/platform/platform_info.dart';
import '../../core/toast/toast.dart';
import '../../l10n/l10n.dart';
import '../accounts/accounts_controller.dart';
import '../auth/session_controller.dart';
import 'app_update.dart';

/// The version of the server; null while it is away or older than this.
final serverVersionProvider = FutureProvider.autoDispose<String?>((ref) async {
  try {
    return await ref.watch(apiProvider).serverVersion();
  } on ApiException {
    return null;
  }
});

final systemInfoProvider = Provider<({String kind, String detail})>(
  (_) => systemInfo(),
);

/// What a problem report says by itself: versions, the system and the kinds
/// of accounts. No names, addresses or mail.
class ReportFacts {
  const ReportFacts({
    required this.app,
    required this.server,
    required this.system,
    required this.providers,
  });
  final String app;
  final String? server;
  final ({String kind, String detail}) system;
  final Set<String> providers;

  String get version =>
      ['app $app', 'server ${server ?? 'unknown'}', system.detail].join(', ');

  /// As the person sees it before anything leaves the device.
  @override
  String toString() => [
    'App: $app',
    'Server: ${server ?? 'unknown'}',
    'System: ${system.kind}, ${system.detail}',
    if (providers.isNotEmpty) 'Accounts: ${providers.join(', ')}',
  ].join('\n');

  /// The report form with its fields filled in.
  Uri get form => sourceUrl.replace(
    path: '${sourceUrl.path}/issues/new',
    queryParameters: {
      'template': 'bug_report.yml',
      'version': version,
      'app': system.kind,
      if (providers.isNotEmpty) 'provider': providers.join(', '),
    },
  );
}

Future<void> reportProblem(BuildContext context, WidgetRef ref) async {
  final l = context.l10n;
  final facts = ReportFacts(
    app: ref.read(appVersionProvider),
    server: await ref.read(serverVersionProvider.future),
    system: ref.read(systemInfoProvider),
    providers: {
      for (final a in ref.read(accountsProvider).value ?? const <Account>[])
        a.provider,
    },
  );
  if (!context.mounted) return;
  await showDialog<void>(
    context: context,
    builder: (ctx) => AlertDialog(
      key: const Key('report'),
      icon: const Icon(Icons.bug_report_outlined),
      title: Text(l.reportProblem),
      content: SingleChildScrollView(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          spacing: 12,
          children: [
            Text(l.reportBody),
            Card.filled(
              margin: EdgeInsets.zero,
              child: Padding(
                padding: const EdgeInsets.all(12),
                child: SelectableText(
                  '$facts',
                  key: const Key('report.facts'),
                  style: Theme.of(ctx).textTheme.bodySmall,
                ),
              ),
            ),
            Text(l.reportPublic),
          ],
        ),
      ),
      actions: [
        TextButton(
          key: const Key('report.copy'),
          onPressed: () {
            Clipboard.setData(ClipboardData(text: '$facts'));
            ctx.toasts.show(l.copied);
          },
          child: Text(l.copy),
        ),
        FilledButton(
          key: const Key('report.open'),
          onPressed: () {
            Navigator.pop(ctx);
            launchUrl(facts.form, mode: LaunchMode.externalApplication);
          },
          child: Text(l.reportOpen),
        ),
      ],
    ),
  );
}
