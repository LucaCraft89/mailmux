import 'package:material_ui/material_ui.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../l10n/l10n.dart';

/// Opens a page of the documentation site, such as `accounts/gmail`.
class GuideLink extends StatelessWidget {
  const GuideLink(this.page, {super.key});
  final String page;

  @override
  Widget build(BuildContext context) => TextButton.icon(
    onPressed: () => launchUrl(
      Uri.parse('https://lucacraft89.github.io/mailmux/$page'),
      mode: LaunchMode.externalApplication,
    ),
    icon: const Icon(Icons.open_in_new),
    label: Text(context.l10n.oauthGuide),
  );
}
