import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/core/speech/spoken_text.dart';

void main() {
  test('joins broken lines and leaves out what is only for the eye', () {
    expect(
      spokenPieces(
        'Hello Anna,\n\n'
        'the new plan is at https://www.example.com/a/b?c=d and it is long enough\n'
        'to be broken. Bye!\n'
        '-----------------\n'
        '> • One\u200b thing\n'
        '[image: logo]\n***\n',
      ),
      [
        'Hello Anna,',
        'the new plan is at example.com and it is long enough to be broken. Bye!',
        'One thing',
      ],
    );
    expect(spokenPieces(' \n--\n'), isEmpty);
  });

  test('pieces hold whole sentences and are never very long', () {
    final pieces = spokenPieces('This is a sentence of some length. ' * 30);
    expect(pieces.length, greaterThan(3));
    expect(pieces.every((p) => p.endsWith('.') && p.length <= 240), isTrue);
    final one = spokenPieces('word ' * 300);
    expect(one.every((p) => p.length <= 400), isTrue);
    expect(one.join(' ').split(' '), hasLength(300));
    expect(spokenPieces('x' * 1000).join(), 'x' * 1000);
  });

  test('guesses the language', () {
    String of(String s) => guessLanguage(s, otherwise: 'xx');
    expect(of('The train leaves at nine and you have to be there.'), 'en');
    expect(of('Ciao, ti scrivo per la cena: non sono sicuro che vada.'), 'it');
    expect(of('Wir haben die Rechnung für Sie, und sie ist nicht hoch.'), 'de');
    expect(of('Nous vous écrivons pour votre commande dans les délais.'), 'fr');
    expect(of('Hola, los libros que pides están en la tienda por hoy.'), 'es');
    expect(of('会議は明日の午後です。よろしくお願いします。'), 'ja');
    expect(of('OK 123'), 'xx');
  });
}
