import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../core/brand.dart';
import '../../l10n/l10n.dart';
import 'app_update.dart';
import 'report_problem.dart';

/// Settings: which version this is and where its source is. The AGPL gives
/// every user of a server a right to the source.
class AboutPanel extends ConsumerWidget {
  const AboutPanel({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final server = ref.watch(serverVersionProvider).value;
    final update = ref.watch(appUpdateProvider);
    final color = Theme.of(context).colorScheme.primary;
    return Column(
      children: [
        ListTile(
          contentPadding: EdgeInsets.zero,
          leading: MailmuxMark(size: 32, color: color),
          title: const Text('Mailmux'),
          subtitle: Text(
            [
              l.aboutVersion(ref.watch(appVersionProvider)),
              if (server != null) l.aboutServer(server),
            ].join('\n'),
          ),
          trailing: update == null
              ? null
              : FilledButton.tonal(
                  key: const Key('about.update'),
                  onPressed: () => offerAppUpdate(context, ref),
                  child: Text(l.appUpdate),
                ),
        ),
        ListTile(
          key: const Key('about.report'),
          contentPadding: EdgeInsets.zero,
          leading: const Icon(Icons.bug_report_outlined),
          title: Text(l.reportProblem),
          subtitle: Text(l.reportHint),
          trailing: const Icon(Icons.chevron_right),
          onTap: () => reportProblem(context, ref),
        ),
        ListTile(
          key: const Key('about.source'),
          contentPadding: EdgeInsets.zero,
          leading: const Icon(Icons.code),
          title: Text(l.aboutSource),
          subtitle: Text(l.aboutLicence),
          trailing: const Icon(Icons.open_in_new),
          onTap: () =>
              launchUrl(sourceUrl, mode: LaunchMode.externalApplication),
        ),
        ListTile(
          key: const Key('about.licences'),
          contentPadding: EdgeInsets.zero,
          leading: const Icon(Icons.description_outlined),
          title: Text(l.aboutLibraries),
          trailing: const Icon(Icons.chevron_right),
          onTap: () => showLicensePage(
            context: context,
            applicationName: 'Mailmux',
            applicationVersion: appVersion,
            applicationIcon: Padding(
              padding: const EdgeInsets.all(12),
              child: MailmuxMark(size: 56, color: color),
            ),
          ),
        ),
      ],
    );
  }
}
