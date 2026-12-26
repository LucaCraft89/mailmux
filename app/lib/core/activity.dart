/// What the app waits for at the moment, for the loading screens to say.
class Doing {
  Doing._(this.step, this.host, this.request) : since = DateTime.now();

  final DoingStep step;

  /// The server asked, and what for: `GET /threads`.
  final String? host;
  final String? request;
  final DateTime since;

  /// Bytes of the answer so far; null before it begins.
  int? received;

  void done() => _all.remove(this);
}

enum DoingStep {
  signIn,
  savedMail,
  connect,
  user,
  mailList,
  mail,
  accounts,
  settings,
  other,
}

final _all = <Doing>[];

/// Oldest first: what hangs comes before what waits for it.
List<Doing> get doings => List.unmodifiable(_all);

/// Something on this device. Call [Doing.done] at the end.
Doing beginStep(DoingStep step) => _begin(Doing._(step, null, null));

Doing beginRequest(String host, String method, String path) => _begin(
  Doing._(
    method == 'GET' ? _stepOf(path) : DoingStep.other,
    host,
    '$method ${path.replaceAll(_id, '…')}',
  ),
);

Doing _begin(Doing d) {
  _all.add(d);
  return d;
}

final _id = RegExp(r'[0-9a-fA-F]{8}-[0-9a-fA-F-]{27}|(?<=/)[^/]*[@%][^/]*');

DoingStep _stepOf(String path) => switch (path.split('/')[1]) {
  'setup' => DoingStep.connect,
  'auth' => DoingStep.user,
  'threads' when path == '/threads' => DoingStep.mailList,
  'threads' || 'messages' => DoingStep.mail,
  'accounts' || 'mailboxes' => DoingStep.accounts,
  'prefs' => DoingStep.settings,
  _ => DoingStep.other,
};
