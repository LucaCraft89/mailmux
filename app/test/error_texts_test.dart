import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/core/api/api_error.dart';
import 'package:mailmux/l10n/l10n.dart';

void main() {
  test('a full disk on the server has its own words', () {
    for (final lang in ['en', 'it']) {
      final l = lookupAppLocalizations(Locale(lang));
      String said(int status) =>
          describeError(l, ApiException.fromResponse(status, 'x'));
      expect(said(507), l.errorDiskFull);
      expect(said(500), l.errorServer);
      expect(l.errorDiskFull, isNot(l.errorServer));
    }
  });
}
