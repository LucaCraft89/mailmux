import 'package:material_ui/material_ui.dart';

import '../../l10n/l10n.dart';
import '../theme/theme_settings.dart';

/// Under the addresses of a message that will be encrypted: whether everybody
/// it goes to can read it, and what to do about those who cannot.
class EncryptBar extends StatelessWidget {
  const EncryptBar({
    super.key,
    required this.missing,
    required this.failed,
    required this.onAddKey,
    required this.onOff,
  });

  /// Addresses without a key; null while they are looked up.
  final List<String>? missing;

  /// They could not be looked up now.
  final bool failed;
  final void Function(String address) onAddKey;
  final VoidCallback onOff;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final cs = t.colorScheme;
    final without = missing ?? const <String>[];
    final stuck = without.isNotEmpty;
    final fg = stuck ? cs.onTertiaryContainer : cs.onSurface;
    final compact = TextButton.styleFrom(
      visualDensity: VisualDensity.compact,
      foregroundColor: stuck ? fg : null,
    );
    return Material(
      key: const Key('compose.encrypted'),
      color: stuck ? cs.tertiaryContainer : cs.surfaceContainerHigh,
      borderRadius: Corners.of(context, 12),
      child: Padding(
        padding: const EdgeInsets.fromLTRB(12, 12, 4, 4),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Icon(
              stuck ? Icons.key_off_outlined : Icons.lock_outline,
              color: fg,
            ),
            const SizedBox(width: 10),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    failed
                        ? l.encryptCheckLater
                        : missing == null
                        ? l.encryptLooking
                        : stuck
                        ? l.encryptMissing(without.join(', '))
                        : l.encryptOn,
                    style: t.textTheme.bodyMedium?.copyWith(color: fg),
                  ),
                  Wrap(
                    children: [
                      for (final a in without)
                        TextButton(
                          key: Key('compose.key.$a'),
                          style: compact,
                          onPressed: () => onAddKey(a),
                          child: Text(
                            without.length == 1
                                ? l.encryptAddKey
                                : l.encryptAddKeyOf(a),
                          ),
                        ),
                      TextButton(
                        key: const Key('compose.encrypt.off'),
                        style: compact,
                        onPressed: onOff,
                        child: Text(l.encryptOff),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}
