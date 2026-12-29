import 'dart:convert';
import 'dart:ui' show Brightness;

import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../l10n/gen/app_localizations.dart';
import '../api/api_client.dart';
import '../api/models.dart';
import '../widgets/sender_avatar.dart' show initialOf, letterColors;
import 'home_widget_none.dart'
    if (dart.library.io) 'home_widget_io.dart'
    as impl;

/// The inbox on the home screen of the phone. Null where there is none.
abstract class HomeWidget {
  /// Shows what is in the inbox now, if there is a widget. With [tabs] it is
  /// the first tab; without it as it was the last time. False: the server
  /// did not say.
  Future<bool> refresh(MailmuxApi api, {bool? tabs});

  /// Nobody is signed in any more.
  Future<void> clear();

  /// Whether the home screen lets an app add one.
  Future<bool> canAdd();

  /// Has the home screen ask where to put one.
  Future<void> add();
}

final homeWidgetProvider = Provider<HomeWidget?>((ref) => impl.homeWidget());

/// Whether *Settings* offers to add one.
final canAddHomeWidgetProvider = FutureProvider<bool>(
  (ref) async => await ref.watch(homeWidgetProvider)?.canAdd() ?? false,
);

/// Has the app open what is tapped there.
void startHomeWidget() => impl.startHomeWidget();

/// What the widget is told, see `MailWidget.kt`. [picture] gives the file
/// with the picture of a sender.
String homeWidgetMail(
  List<ThreadSummary> threads, {
  required int unread,
  required AppLocalizations l,
  required String? Function(ThreadSummary) picture,
}) => jsonEncode({
  'unread': unread,
  'rows': [
    for (final t in threads)
      {
        'id': t.id,
        'notice': jsonEncode({'thread': t.id, 'subject': t.subject}),
        'who': t.participants.isEmpty ? l.noSender : t.participants.join(', '),
        'subject': t.subject.isEmpty ? l.noSubject : t.subject,
        'snippet': t.snippet,
        'date': t.lastDate?.millisecondsSinceEpoch ?? 0,
        'unread': t.unread,
        'letter': initialOf(t.avatarName, t.avatarAddr),
        'background': letterColors(
          t.avatarAddr,
          Brightness.light,
        ).$1.toARGB32(),
        'foreground': letterColors(
          t.avatarAddr,
          Brightness.light,
        ).$2.toARGB32(),
        'picture': picture(t) ?? '',
      },
  ],
});
