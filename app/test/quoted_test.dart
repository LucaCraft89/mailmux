import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/features/compose/compose_draft.dart';
import 'package:mailmux/features/mail/quoted.dart';

void main() {
  String? html(String s) {
    final at = quoteStartHtml(s);
    return at == null ? null : s.substring(0, at);
  }

  String? text(String s) {
    final at = quoteStartText(s);
    return at == null ? null : s.substring(0, at).trim();
  }

  const own = '<div dir="ltr">Yes, fine.</div>';

  test('Gmail', () {
    const q =
        '<div class="gmail_quote gmail_quote_container"><div dir="ltr" class="gmail_attr">On Fri, 3 Mar 2026 at 10:00, Anna &lt;<a href="mailto:a@b.example">a@b.example</a>&gt; wrote:<br></div>'
        '<blockquote class="gmail_quote" style="margin:0"><div>Shall we?<blockquote>older</blockquote></div></blockquote></div>';
    expect(html('$own<br>$q'), '$own<br>');
    // Gmail puts the signature below by default.
    expect(
      html(
        '$own$q<div><br></div><span class="gmail_signature_prefix">-- </span><br><div dir="ltr" class="gmail_signature">Bob<img src="data:x"></div>',
      ),
      own,
    );
    // Written below or between.
    expect(html('$own$q<div>And one more thing</div>'), isNull);
    expect(html('$q<div>And one more thing</div>'), isNull);
    // Nothing else to show.
    expect(html(q), isNull);
    expect(
      html(
        '$own<div class="gmail_quote"><div class="gmail_attr">---------- Forwarded message ---------<br>From: Anna</div>x</div>',
      ),
      isNull,
    );
  });

  test('what follows the quote stays', () {
    String? shown(String s) {
      final q = quoteInHtml(s);
      return q == null ? null : s.replaceRange(q.start, q.end, '');
    }

    const q =
        '<div class="gmail_quote"><div class="gmail_attr">Il Mer 25 Nov 2026, 14:36 Anna &lt;a@b.example&gt; ha scritto:<br></div><blockquote><div>Va bene?</div><blockquote>older</blockquote></blockquote></div>';
    expect(
      shown('$own$q<p>Sent to you alone.</p>'),
      '$own<p>Sent to you alone.</p>',
    );
    expect(shown('$own$q<img src="data:x">'), '$own<img src="data:x">');
    // Answers between the lines, or only below.
    expect(
      shown('$own$q<p>Yes</p><blockquote>b</blockquote><p>No</p>'),
      isNull,
    );
    expect(shown('$q<p>Yes</p>'), isNull);
  });

  test('Apple Mail, Thunderbird, Outlook and Yahoo', () {
    expect(
      html(
        '$own<br><blockquote><div>Il giorno 3 mar 2026, alle ore 10:00, Anna &lt;a@b.example&gt; ha scritto:</div><br><div>Va bene?</div></blockquote><br>',
      ),
      '$own<br>',
    );
    expect(
      html(
        '<p>Yes.</p><div class="moz-cite-prefix">On 03/03/2026 10:00, Anna wrote:<br></div><blockquote cite="mid:x"><p>Shall we?</p></blockquote>',
      ),
      '<p>Yes.</p>',
    );
    expect(
      html(
        '<div class="WordSection1"><p>Yes.</p><div><div style="border:none;border-top:solid #E1E1E1 1.0pt;padding:3.0pt 0cm 0cm 0cm"><p><b>From:</b> Anna &lt;a@b.example&gt;<br><b>Sent:</b> Friday<br><b>To:</b> Bob</p></div></div><p>Shall we?</p></div>',
      ),
      '<div class="WordSection1"><p>Yes.</p><div>',
    );
    expect(
      html(
        '$own<hr style="display:inline-block;width:98%"><div><b>Da:</b> Anna<br><b>Inviato:</b> venerdì<br></div><div>Va bene?</div>',
      ),
      own,
    );
    expect(
      html(
        '$own<div class="yahoo_quoted"><div>On Friday, Anna wrote:</div><div>x</div></div>',
      ),
      own,
    );
  });

  test('leaves what is no quoted mail', () {
    expect(html(own), isNull);
    expect(
      html('<p>As the poet says</p><blockquote>To be or not</blockquote>'),
      isNull,
    );
    expect(html('<p>News</p><hr><p>Read us at x</p>'), isNull);
    expect(html('<div style="border-top:solid 1px">Total: 3</div>'), isNull);
    expect(text('Hello\nthere'), isNull);
    expect(text('> only a quote'), isNull);
    expect(text('> Shall we?\nYes\n> When?\nMonday'), isNull);
    expect(isForwardSubject('Fwd: x'), isTrue);
    expect(isForwardSubject('I: x'), isTrue);
    expect(isForwardSubject('Re: x'), isFalse);
    expect(isForwardSubject('Invoice: x'), isFalse);
  });

  test('plain text', () {
    expect(
      text('Yes.\n\nOn Friday, Anna wrote:\n> Shall we?\n>\n> Anna\n'),
      'Yes.',
    );
    expect(
      text(
        'Yes.\n\nOn Friday, 3 March, Anna\n<a@b.example> wrote:\n\n> Shall we?',
      ),
      'Yes.',
    );
    expect(text('Yes.\n\n> Shall we?\n\n-- \nBob'), 'Yes.');
    expect(text('Ok\n-----Original Message-----\nFrom: x\n\nold'), 'Ok');
    expect(
      text('One:\n\n> Shall we?\nYes\n\n> When?\n'),
      'One:\n\n> Shall we?\nYes',
    );
  });

  test('what Mailmux writes itself', () {
    const by = 'Il giorno 3 mar 2026, Anna ha scritto:';
    final q = ComposeDraft.quoteHtml(by, 'Va bene?\nAnna');
    expect(html('<p>Sì.</p>$q'), startsWith('<p>Sì.</p><p><br>'));
    expect(text('Sì.\n\n$by\n${ComposeDraft.quote('Va bene?')}\n'), 'Sì.');
  });

  test('a long mail is quick', () {
    final s = '$own${'<table><tr><td>cell</td></tr></table><hr>' * 20000}';
    final t = Stopwatch()..start();
    expect(html(s), isNull);
    expect(t.elapsedMilliseconds, lessThan(1500));
  });
}
