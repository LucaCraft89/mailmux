import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../core/api/models.dart';
import '../../core/brand.dart';
import '../../core/platform/platform_info.dart';
import '../../core/util/app_version.dart';
import '../../l10n/l10n.dart';
import '../live/live_events.dart';

final appVersionProvider = Provider<String>((_) => appVersion);

/// How the name of the file for this device ends. Null where the app is not
/// one of the published ones: in the browser, the server brings it.
final appFileProvider = Provider<String?>((_) => appFile());

/// A version of this app that is newer than the one that runs, and its file.
/// The server knows of it, so the app itself asks nobody.
final appUpdateProvider = Provider<({AppsEvent apps, Uri file})?>((ref) {
  final suffix = ref.watch(appFileProvider);
  if (suffix == null) return null;
  final apps = ref.watch(liveEventsProvider.select((s) => s.apps));
  if (apps == null) return null;
  if (!isNewerVersion(apps.version, ref.watch(appVersionProvider))) return null;
  for (final f in apps.files) {
    final url = Uri.tryParse(f.url);
    if (f.name.endsWith(suffix) && url != null && url.isScheme('https')) {
      return (apps: apps, file: url);
    }
  }
  return null;
});

/// Says what is new and opens the download in the browser.
Future<void> offerAppUpdate(BuildContext context, WidgetRef ref) async {
  final found = ref.read(appUpdateProvider);
  if (found == null) return;
  final l = context.l10n;
  final page = Uri.tryParse(found.apps.url);
  final suffix = ref.read(appFileProvider) ?? '';
  await showDialog<void>(
    context: context,
    builder: (context) => AlertDialog(
      key: const Key('appUpdate'),
      icon: const Icon(Icons.system_update_alt),
      title: Text(l.appUpdateTitle(found.apps.version)),
      content: Text(
        [
          l.appUpdateNow(ref.read(appVersionProvider)),
          if (suffix.endsWith('.apk'))
            l.appUpdateAndroid
          else if (suffix.endsWith('.AppImage'))
            l.appUpdateAppImage
          else if (suffix.endsWith('.zip'))
            l.appUpdateWindows
          else
            l.appUpdateDeb,
        ].join('\n\n'),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: Text(l.later),
        ),
        if (page != null && page.isScheme('https'))
          TextButton(
            key: const Key('appUpdate.notes'),
            onPressed: () =>
                launchUrl(page, mode: LaunchMode.externalApplication),
            child: Text(l.updateNotes),
          ),
        FilledButton(
          key: const Key('appUpdate.download'),
          onPressed: () {
            Navigator.pop(context);
            launchUrl(found.file, mode: LaunchMode.externalApplication);
          },
          child: Text(l.download),
        ),
      ],
    ),
  );
}
