import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/features/compose/forgotten_file.dart';

void main() {
  test('only what the user wrote counts', () {
    expect(speaksOfAttachment('Hi', 'See the attached file.'), 'attached');
    expect(speaksOfAttachment('', 'Ti allego il preventivo'), 'allego');
    expect(speaksOfAttachment('Preventivo in allegato', 'Ciao'), 'allegato');
    expect(speaksOfAttachment('', 'Veuillez trouver ci-joint'), 'ci-joint');
    expect(speaksOfAttachment('', '<p>Anbei die <b>Datei</b></p>'), 'Anbei');
    expect(speaksOfAttachment('', 'Unattached, reallegato, allegory'), isNull);
    expect(speaksOfAttachment('Re: Attached plans', 'Thanks!'), isNull);
    expect(
      speaksOfAttachment(
        '',
        'Thanks!\n\nAnna wrote:\n> see attached\n>> attached',
      ),
      isNull,
    );
    expect(
      speaksOfAttachment('', '<p>Ok</p><blockquote>attached</blockquote>'),
      isNull,
    );
    expect(
      speaksOfAttachment(
        '',
        'FYI\n\n---------- Forwarded message ---------\nFrom: x\n\nattached',
      ),
      isNull,
    );
    expect(
      speaksOfAttachment(
        '',
        'Hi\n--\nThe attached is confidential',
        signature: '--\nThe attached is confidential',
      ),
      isNull,
    );
  });
}
