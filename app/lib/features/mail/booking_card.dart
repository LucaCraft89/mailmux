import 'package:material_ui/material_ui.dart';

import '../../core/api/models.dart';
import '../../l10n/l10n.dart';
import 'calendar_button.dart';
import 'invite_card.dart' show eventTime;
import '../theme/theme_settings.dart';

/// A ticket or reservation found in a message.
class BookingCard extends StatelessWidget {
  const BookingCard({
    super.key,
    required this.booking,
    required this.index,
    this.messageId,
    this.auto,
  });
  final Booking booking;
  final int index;

  /// Null when adding it to the calendar is not offered.
  final String? messageId;

  /// The calendar it went to on its own.
  final String? auto;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final b = booking;
    final fg = b.cancelled ? cs.onErrorContainer : cs.onSurface;
    final (icon, kind) = switch (b.kind) {
      'flight' => (Icons.flight, l.bookingFlight),
      'train' => (Icons.train_outlined, l.bookingTrain),
      'bus' => (Icons.directions_bus_outlined, l.bookingBus),
      'lodging' => (Icons.hotel_outlined, l.bookingLodging),
      'restaurant' => (Icons.restaurant, l.bookingRestaurant),
      'car' => (Icons.directions_car_outlined, l.bookingCar),
      _ => (Icons.confirmation_number_outlined, l.bookingEvent),
    };
    final small = theme.textTheme.bodyMedium?.copyWith(color: fg);
    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: Material(
        key: Key('booking.$index'),
        color: b.cancelled ? cs.errorContainer : cs.surfaceContainerHigh,
        borderRadius: Corners.of(context, 12),
        child: Padding(
          padding: const EdgeInsets.all(12),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(icon, color: fg),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      b.cancelled ? l.bookingCancelled(kind) : kind,
                      style: theme.textTheme.labelMedium?.copyWith(color: fg),
                    ),
                    Text(
                      b.title,
                      style: theme.textTheme.titleMedium?.copyWith(
                        color: fg,
                        decoration: b.cancelled
                            ? TextDecoration.lineThrough
                            : null,
                      ),
                    ),
                    Text(
                      eventTime(
                        b.start,
                        b.end,
                        b.allDay ? l.inviteAllDay : null,
                        Localizations.localeOf(context).toString(),
                      ),
                      style: small,
                    ),
                    if (b.location case final place? when place != b.title)
                      Text(place, style: small),
                    if (b.reference case final r?)
                      SelectableText(l.bookingReference(r), style: small),
                    if (messageId case final id?)
                      Transform.translate(
                        offset: const Offset(-12, 0),
                        child: CalendarButton(
                          messageId: id,
                          cancelled: b.cancelled,
                          booking: index,
                          auto: auto,
                        ),
                      ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
