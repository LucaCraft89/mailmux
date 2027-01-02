import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_error.dart';
import '../../core/browser_login/browser_login.dart';
import '../../l10n/l10n.dart';
import 'session_controller.dart';

/// Lets in the app that sent the user to this browser, once signed in here.
class AppRequestHost extends ConsumerStatefulWidget {
  const AppRequestHost({super.key, required this.child});
  final Widget child;

  @override
  ConsumerState<AppRequestHost> createState() => _AppRequestHostState();
}

class _AppRequestHostState extends ConsumerState<AppRequestHost> {
  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => _ask());
  }

  Future<void> _ask() async {
    final link = ref.read(appRequestProvider);
    final request = link.pending;
    if (request == null || !mounted) return;
    await showDialog<void>(
      context: context,
      barrierDismissible: false,
      builder: (_) => _AppRequestDialog(request: request),
    );
    link.done();
  }

  @override
  Widget build(BuildContext context) => widget.child;
}

class _AppRequestDialog extends ConsumerStatefulWidget {
  const _AppRequestDialog({required this.request});
  final AppRequest request;

  @override
  ConsumerState<_AppRequestDialog> createState() => _AppRequestDialogState();
}

class _AppRequestDialogState extends ConsumerState<_AppRequestDialog> {
  bool _busy = false;
  String? _error;
  Uri? _back;

  Future<void> _allow() async {
    final l = context.l10n;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final code = await ref
          .read(apiProvider)
          .allowApp(
            challenge: widget.request.challenge,
            deviceName: widget.request.device,
          );
      final back = widget.request.back(code);
      final link = ref.read(appRequestProvider)..done();
      if (mounted) setState(() => _back = back);
      link.leave(back);
    } on ApiException catch (e) {
      if (mounted) setState(() => _error = describeError(l, e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final t = Theme.of(context);
    final back = _back;
    return AlertDialog(
      scrollable: true,
      icon: const Icon(Icons.devices),
      title: Text(back == null ? l.appRequestTitle : l.browserLoginDone),
      content: SizedBox(
        width: 420,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              back == null
                  ? l.appRequestText(
                      ref.watch(currentUserProvider)?.email ?? '',
                    )
                  : l.browserLoginDoneHint,
            ),
            if (back == null && widget.request.device.isNotEmpty) ...[
              const SizedBox(height: 12),
              Text(widget.request.device, style: t.textTheme.bodySmall),
            ],
            if (_error != null) ...[
              const SizedBox(height: 12),
              Text(_error!, style: TextStyle(color: t.colorScheme.error)),
            ],
          ],
        ),
      ),
      actions: [
        TextButton(
          key: const Key('appRequest.cancel'),
          onPressed: _busy ? null : () => Navigator.of(context).pop(),
          child: Text(back == null ? l.cancel : l.close),
        ),
        // Browsers may refuse to open an app unless it is pressed for.
        if (back == null || widget.request.to == 'app')
          FilledButton(
            key: const Key('appRequest.allow'),
            onPressed: _busy
                ? null
                : back == null
                ? _allow
                : () => ref.read(appRequestProvider).leave(back),
            child: Text(back == null ? l.appRequestAllow : l.appRequestOpen),
          ),
      ],
    );
  }
}
