import '../api/models.dart';
import 'sso.dart';

void capture() {}

SsoBrowser ssoBrowser() => const _NoSso();

class _NoSso implements SsoBrowser {
  const _NoSso();
  @override
  bool get supported => false;
  @override
  void leave(SsoStart start, {required bool link}) =>
      throw UnsupportedError('');
  @override
  SsoReturn? takeReturn() => null;
}
