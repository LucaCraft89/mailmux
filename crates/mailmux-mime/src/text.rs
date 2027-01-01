//! Plain text of a message's parts: for lists, search and quotes in answers.

use std::cell::RefCell;

use html5ever::tendril::StrTendril;
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts};

/// What `html` says, with its paragraphs, list items and table rows on lines
/// of their own. Goes through the tags one by one: building a tree takes
/// forever when a mail nests them deep enough.
pub(crate) fn of_html(html: &str) -> String {
    let input = BufferQueue::default();
    // A chunk of this kind holds up to 4 GB.
    input.push_back(StrTendril::from_slice(html));
    let t = Tokenizer::new(Lines::default(), TokenizerOpts::default());
    let _ = t.feed(&input);
    t.end();
    let out = t.sink.0.into_inner().out;
    out.trim_end().to_string()
}

#[derive(Default)]
struct Lines(RefCell<Text>);

impl TokenSink for Lines {
    type Handle = ();

    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        let mut out = self.0.borrow_mut();
        match token {
            Token::CharacterTokens(t) if !out.hidden => out.text(&t),
            Token::TagToken(tag) => return out.tag(&tag),
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

#[derive(Default)]
struct Text {
    out: String,
    /// A space, or that many line ends, before what comes next.
    space: bool,
    ends: usize,
    /// What comes next is a list item.
    item: bool,
    /// In a style, a script or the title.
    hidden: bool,
    /// How many elements are open that keep spaces and line breaks.
    pre: usize,
    /// The paragraph is one of Word's or Outlook's: they make one of every
    /// line.
    line: bool,
}

impl Text {
    fn tag(&mut self, tag: &Tag) -> TokenSinkResult<()> {
        let open = tag.kind == TagKind::StartTag;
        match &*tag.name {
            name @ ("style" | "script" | "title") => {
                self.hidden = open;
                if open {
                    return TokenSinkResult::RawData(match name {
                        "style" => RawKind::Rawtext,
                        "script" => RawKind::ScriptData,
                        _ => RawKind::Rcdata,
                    });
                }
            }
            "br" => self.line_end(),
            "pre" => {
                self.pre = if open { self.pre + 1 } else { self.pre.saturating_sub(1) };
                self.lines(1);
            }
            "p" => {
                if open {
                    self.line = tag.attrs.iter().any(|a| &*a.name.local == "class" && a.value.contains("Mso"));
                }
                self.lines(if self.line { 1 } else { 2 });
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => self.lines(2),
            "li" => {
                self.lines(1);
                self.item = open;
            }
            "div" | "ul" | "ol" | "dl" | "dt" | "dd" | "table" | "tr" | "caption" | "blockquote" | "hr" | "address" | "article" | "aside"
            | "center" | "details" | "summary" | "fieldset" | "figure" | "figcaption" | "footer" | "form" | "header" | "main" | "nav"
            | "section" | "option" => self.lines(1),
            "td" | "th" => self.space = self.ends == 0,
            _ => {}
        }
        TokenSinkResult::Continue
    }

    fn lines(&mut self, n: usize) {
        self.ends = self.ends.max(n);
        self.space = false;
    }

    /// Of the text itself: two of them leave an empty line.
    fn line_end(&mut self) {
        self.flush();
        while self.out.ends_with(' ') {
            self.out.pop();
        }
        if !self.out.is_empty() && !self.out.ends_with("\n\n") {
            self.out.push('\n');
        }
    }

    fn flush(&mut self) {
        let ends = std::mem::take(&mut self.ends);
        if ends > 0 && !self.out.is_empty() {
            while self.out.ends_with(' ') {
                self.out.pop();
            }
            let there = self.out.len() - self.out.trim_end_matches('\n').len();
            self.out.extend(std::iter::repeat_n('\n', ends.saturating_sub(there)));
        }
        if std::mem::take(&mut self.space) && !self.out.is_empty() && !self.out.ends_with(['\n', ' ']) {
            self.out.push(' ');
        }
        if std::mem::take(&mut self.item) {
            self.out.push_str("- ");
        }
    }

    fn text(&mut self, t: &str) {
        let as_is = self.pre > 0;
        for c in t.chars() {
            match c {
                '\n' if as_is => self.line_end(),
                '\r' | '\u{FEFF}' => {}
                c if as_is && c.is_whitespace() => {
                    self.flush();
                    self.out.push(c);
                }
                // Collapsed, and none at the start of a line.
                c if c.is_whitespace() => self.space = self.ends == 0,
                c => {
                    self.flush();
                    self.out.push(c);
                }
            }
        }
    }
}

/// The lines of a `format=flowed` text as they were written (RFC 3676): a
/// program that sends such text cuts them, and leaves a space at the end.
pub(crate) fn unflowed(text: &str, delsp: bool) -> String {
    let mut out = String::with_capacity(text.len());
    // How deep the line is quoted that goes on.
    let mut goes_on: Option<usize> = None;
    for (i, line) in text.lines().enumerate() {
        let rest = line.trim_start_matches('>');
        let depth = line.len() - rest.len();
        let rest = rest.strip_prefix(' ').unwrap_or(rest);
        let signature = rest == "-- ";
        if goes_on != Some(depth) || signature {
            if goes_on.is_some() {
                out.truncate(out.trim_end_matches(' ').len());
            }
            if i > 0 {
                out.push('\n');
            }
            out.extend(std::iter::repeat_n('>', depth));
            if depth > 0 {
                out.push(' ');
            }
        }
        let flowed = rest.ends_with(' ') && !signature;
        out.push_str(if flowed && delsp { &rest[..rest.len() - 1] } else { rest });
        goes_on = flowed.then_some(depth);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_keeps_its_lines() {
        let t = |h: &str| of_html(h);
        assert_eq!(t("<div>Ciao Alex,</div><div><br></div><div>a  domani\n</div><div>Bea</div>"), "Ciao Alex,\n\na domani\nBea");
        assert_eq!(t("<p>Ciao&nbsp;Alex</p><ul><li>uno<li>due</ul><table><tr><td>a<td>b<tr><td>c<td>d</table><a href=x>link</a>"), "Ciao Alex\n\n- uno\n- due\na b\nc d\nlink");
        assert_eq!(t("<head><title>T</title><style>p{}</style></head><h1>A</h1>b <b>c</b>, d<script>x</script>"), "A\n\nb c, d");
        assert_eq!(t("<p class=MsoNormal>a</p><p class=MsoNormal>b</p><p class=MsoNormal>&nbsp;</p><p class=MsoNormal>c</p>"), "a\nb\nc");
        assert_eq!(t("a<br>b<br><br><br><br>c"), "a\nb\n\nc");
        assert_eq!(t("<pre>x\n  y</pre>z"), "x\n  y\nz");
        assert_eq!(t("so<b>me</b>thing &lt;b&gt;"), "something <b>");
        assert_eq!(t(""), "");
        assert_eq!(t("<title>a<b</title><script>if (a<b) '</div>'</script>x<style>a"), "x");
        assert_eq!(t("a<!-- b --><![CDATA[c]]>d &euro; &#8364; <unknown>e"), "ad € € e");
    }

    #[test]
    fn hostile_html_takes_no_time() {
        let begin = std::time::Instant::now();
        assert_eq!(of_html(&format!("{}x", "<div><b><p>".repeat(200_000))), "x");
        of_html(&"<".repeat(1 << 20));
        of_html(&"<a b='".repeat(1 << 18));
        of_html(&"<br> ".repeat(1 << 18));
        assert!(begin.elapsed().as_secs() < 10);
    }

    #[test]
    fn flowed_lines_are_joined() {
        assert_eq!(unflowed("This is a long \r\nparagraph.\r\n> quoted \r\n> text\r\nAnswer \r\n-- \r\nBea", false), "This is a long paragraph.\n> quoted text\nAnswer\n-- \nBea");
        assert_eq!(unflowed("Donau \ndampf\n  indented\n\nend", true), "Donaudampf\n indented\n\nend");
        assert_eq!(unflowed(" >not quoted\n>> deep", false), ">not quoted\n>> deep");
    }
}
