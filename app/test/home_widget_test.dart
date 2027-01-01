import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/core/home_widget/home_widget.dart';
import 'package:mailmux/core/push/device_push.dart';
import 'package:mailmux/l10n/gen/app_localizations_en.dart';

void main() {
  test('the home screen widget gets its rows, and a tap opens the mail', () {
    ThreadSummary thread(Map<String, Object?> j) => ThreadSummary.fromJson(j);
    final mail = homeWidgetMail(
      [
        thread({
          'id': 't1',
          'subject': 'Dinner "on" Friday?',
          'snippet': 'We could',
          'participants': ['Anna', 'Ben'],
          'unread_count': 1,
          'last_date': '2026-12-29T10:00:00Z',
          'avatar_addr': 'anna@x.example',
          'avatar_name': 'Anna',
        }),
        thread({'id': 't2'}),
      ],
      unread: 4,
      l: AppLocalizationsEn(),
      picture: (t) => t.id == 't1' ? '/pictures/anna' : null,
    );
    final j = jsonDecode(mail) as Map<String, dynamic>;
    expect(j['unread'], 4);
    final [a, b] = (j['rows'] as List).cast<Map<String, dynamic>>();
    expect(a['who'], 'Anna, Ben');
    expect(a['date'], DateTime.utc(2026, 12, 29, 10).millisecondsSinceEpoch);
    expect(
      (a['unread'], a['letter'], a['picture']),
      (true, 'A', '/pictures/anna'),
    );
    expect((b['who'], b['subject']), ('(unknown sender)', '(no subject)'));
    expect((b['date'], b['unread'], b['picture']), (0, false, ''));

    addTearDown(() => openedNotice.value = null);
    openNotice(a['notice'] as String);
    expect(openedNotice.value?.threadId, 't1');
    expect(openedNotice.value?.subject, 'Dinner "on" Friday?');
    // The title of the widget: the inbox.
    openNotice('{"show":"search"}');
    expect(openedNotice.value?.show, 'search');
    openNotice('{}');
    expect(openedNotice.value?.threadId, null);
  });
}
