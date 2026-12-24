import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/api/api_client.dart';
import '../../core/api/api_error.dart';
import '../../l10n/l10n.dart';
import '../auth/session_controller.dart';

/// Asks for a CardDAV or CalDAV server and sign-in, and pops with what
/// [connect] gives. With [url], only the password can be changed.
class DavSignInDialog<T> extends ConsumerStatefulWidget {
  const DavSignInDialog({
    super.key,
    required this.title,
    required this.connect,
    this.url,
    this.username,
  });
  final String title;
  final String? url;
  final String? username;
  final Future<T> Function(
    MailmuxApi api,
    String url,
    String username,
    String password,
  )
  connect;

  @override
  ConsumerState<DavSignInDialog<T>> createState() => _DavSignInDialogState<T>();
}

class _DavSignInDialogState<T> extends ConsumerState<DavSignInDialog<T>> {
  final _form = GlobalKey<FormState>();
  late final _url = TextEditingController(text: widget.url);
  late final _user = TextEditingController(text: widget.username);
  final _password = TextEditingController();
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _url.dispose();
    _user.dispose();
    _password.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    if (_busy || !_form.currentState!.validate()) return;
    final l = context.l10n;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final s = await widget.connect(
        ref.read(apiProvider),
        _url.text.trim(),
        _user.text.trim(),
        _password.text,
      );
      if (mounted) Navigator.of(context).pop(s);
    } on ApiException catch (e) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _error = describeError(l, e);
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final fixed = widget.url != null;
    String? needed(String? v) =>
        (v ?? '').trim().isEmpty ? l.cardDavRequired : null;
    return AlertDialog(
      title: Text(widget.title),
      scrollable: true,
      content: SizedBox(
        width: 440,
        child: Form(
          key: _form,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              TextFormField(
                key: const Key('dav.url'),
                controller: _url,
                enabled: !fixed && !_busy,
                autofocus: !fixed,
                keyboardType: TextInputType.url,
                autocorrect: false,
                decoration: InputDecoration(
                  labelText: l.cardDavUrl,
                  hintText: 'cloud.example.com',
                ),
                validator: needed,
              ),
              const SizedBox(height: 8),
              TextFormField(
                key: const Key('dav.username'),
                controller: _user,
                enabled: !fixed && !_busy,
                autocorrect: false,
                decoration: InputDecoration(labelText: l.cardDavUsername),
                validator: needed,
              ),
              const SizedBox(height: 8),
              TextFormField(
                key: const Key('dav.password'),
                controller: _password,
                enabled: !_busy,
                autofocus: fixed,
                obscureText: true,
                decoration: InputDecoration(
                  labelText: l.password,
                  helperText: l.cardDavPasswordHint,
                  helperMaxLines: 4,
                ),
                validator: (v) => (v ?? '').isEmpty ? l.cardDavRequired : null,
                onFieldSubmitted: (_) => _submit(),
              ),
              if (_error != null)
                Padding(
                  padding: const EdgeInsets.only(top: 12),
                  child: Text(
                    _error!,
                    style: TextStyle(
                      color: Theme.of(context).colorScheme.error,
                    ),
                  ),
                ),
            ],
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: _busy ? null : () => Navigator.of(context).pop(),
          child: Text(l.cancel),
        ),
        FilledButton(
          key: const Key('dav.save'),
          onPressed: _busy ? null : _submit,
          child: _busy
              ? const SizedBox.square(
                  dimension: 18,
                  child: CircularProgressIndicator(strokeWidth: 2),
                )
              : Text(l.cardDavConnect),
        ),
      ],
    );
  }
}
