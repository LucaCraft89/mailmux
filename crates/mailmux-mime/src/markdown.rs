//! A message's formatted text as Markdown, to go on writing it.

use std::cell::RefCell;

use html5ever::tendril::StrTendril;
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts};

/// Deepest quote and list kept.
const DEEPEST: usize = 6;

/// `html` as Markdown, where a line end is a line break. None when nothing
/// in it is formatted. Pictures, tables, colours and fonts are lost.
pub fn markdown(html: &str) -> Option<String> {
    let input = BufferQueue::default();
    input.push_back(StrTendril::from_slice(html));
    let t = Tokenizer::new(Sink::default(), TokenizerOpts::default());
    let _ = t.feed(&input);
    t.end();
    let mut w = t.sink.0.into_inner();
    w.line();
    w.as_written();
    w.formatted.then(|| w.out.trim_end_matches('\n').to_string())
}

#[derive(Default)]
struct Sink(RefCell<Writer>);

impl TokenSink for Sink {
    type Handle = ();

    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        let mut w = self.0.borrow_mut();
        match token {
            Token::CharacterTokens(t) if !w.hidden => w.text(&t),
            Token::TagToken(tag) => return w.tag(&tag),
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

/// What is open around a piece of text, the outermost first.
#[derive(Clone, PartialEq, Eq)]
enum Mark {
    Link(String),
    Bold,
    Italic,
    Strike,
    Code,
}

#[derive(Default)]
struct Writer {
    out: String,
    formatted: bool,
    /// The line being read: its pieces, and a space before the next one.
    pieces: Vec<(Vec<Mark>, String)>,
    space: bool,
    /// Line ends before the next line.
    ends: usize,
    hidden: bool,
    link: Option<String>,
    bold: usize,
    italic: usize,
    strike: usize,
    code: usize,
    heading: usize,
    quotes: usize,
    /// How deep the last line was quoted.
    quoted: usize,
    /// The number of the last item of each open list; None for bullets.
    lists: Vec<Option<usize>>,
    /// The next line starts an item.
    item: bool,
    pre: usize,
    /// The preformatted text read so far.
    kept: String,
}

impl Writer {
    fn tag(&mut self, tag: &Tag) -> TokenSinkResult<()> {
        let open = tag.kind == TagKind::StartTag;
        let step = |n: usize| if open { n + 1 } else { n.saturating_sub(1) };
        let mut counts = true;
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
                counts = false;
            }
            "b" | "strong" => self.bold = step(self.bold),
            "i" | "em" => self.italic = step(self.italic),
            "s" | "del" | "strike" => self.strike = step(self.strike),
            "code" | "tt" => self.code = step(self.code),
            "a" => {
                let href = tag.attrs.iter().find(|a| &*a.name.local == "href").map(|a| a.value.trim().to_string());
                self.link = href.filter(|h| {
                    let h = h.to_ascii_lowercase();
                    open && ["http://", "https://", "mailto:", "tel:"].iter().any(|s| h.starts_with(s))
                });
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.block(2);
                self.heading = if open { usize::from(tag.name.as_bytes()[1] - b'0') } else { 0 };
            }
            "ul" | "ol" => {
                self.block(if self.lists.is_empty() || self.lists.len() == 1 && !open { 2 } else { 1 });
                if open {
                    self.lists.push((&*tag.name == "ol").then_some(0));
                } else {
                    self.lists.pop();
                }
                self.item = false;
            }
            "li" => {
                self.block(1);
                if open && !self.lists.is_empty() {
                    if let Some(Some(n)) = self.lists.last_mut() {
                        *n += 1;
                    }
                    self.item = true;
                }
            }
            "blockquote" => {
                self.block(2);
                self.quotes = step(self.quotes);
            }
            "pre" => {
                self.block(2);
                self.pre = step(self.pre);
                if self.pre == 0 {
                    self.as_written();
                }
            }
            "hr" => {
                self.block(2);
                self.write("---");
                self.ends = 2;
            }
            "br" if self.pre > 0 => self.kept.push('\n'),
            "br" => {
                counts = false;
                if self.pieces.is_empty() {
                    self.ends = (self.ends + 1).min(2);
                } else {
                    self.block(1);
                }
            }
            "p" => {
                counts = false;
                self.block(if self.lists.is_empty() { 2 } else { 1 });
            }
            "div" | "dl" | "dt" | "dd" | "table" | "tr" | "caption" | "address" | "article" | "aside" | "center" | "details"
            | "summary" | "fieldset" | "figure" | "figcaption" | "footer" | "form" | "header" | "main" | "nav" | "section" => {
                counts = false;
                self.block(1);
            }
            "td" | "th" => {
                counts = false;
                self.space = true;
            }
            _ => counts = false,
        }
        self.formatted |= counts;
        TokenSinkResult::Continue
    }

    /// Ends the line, with `n` line ends before the next one.
    fn block(&mut self, n: usize) {
        self.line();
        self.ends = self.ends.max(n);
    }

    fn text(&mut self, t: &str) {
        if self.pre > 0 {
            self.kept.push_str(t);
            return;
        }
        let mut marks = Vec::new();
        marks.extend(self.link.clone().map(Mark::Link));
        for (n, m) in [(self.bold, Mark::Bold), (self.italic, Mark::Italic), (self.strike, Mark::Strike), (self.code, Mark::Code)] {
            // All of a heading is bold as it is.
            if n > 0 && !(m == Mark::Bold && self.heading > 0) {
                marks.push(m);
            }
        }
        for word in t.split_inclusive(char::is_whitespace) {
            let bare = word.trim_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}');
            if bare.is_empty() {
                self.space = true;
                continue;
            }
            self.space |= word.starts_with(char::is_whitespace);
            let space = std::mem::take(&mut self.space) && !self.pieces.is_empty();
            match self.pieces.last_mut() {
                Some((m, s)) if *m == marks => {
                    if space {
                        s.push(' ');
                    }
                    s.push_str(bare);
                }
                last => {
                    // Outside of the marks of both.
                    if let Some((_, s)) = last.filter(|_| space) {
                        s.push(' ');
                    }
                    self.pieces.push((marks.clone(), bare.to_string()));
                }
            }
            self.space = word.ends_with(char::is_whitespace);
        }
    }

    /// Puts out preformatted text as it is.
    fn as_written(&mut self) {
        let kept = std::mem::take(&mut self.kept);
        let kept = kept.trim_matches(['\n', '\r']);
        if kept.trim().is_empty() {
            return;
        }
        let fence = if kept.contains("```") { "~~~~" } else { "```" };
        for l in std::iter::once(fence).chain(kept.lines()).chain([fence]) {
            self.write(l);
            self.ends = 1;
        }
        self.ends = 2;
    }

    /// The line that was read, with its marks.
    fn line(&mut self) {
        self.space = false;
        let pieces = std::mem::take(&mut self.pieces);
        if pieces.iter().all(|p| p.1.trim().is_empty()) {
            return;
        }
        let (mut line, mut open, mut gap) = (String::new(), Vec::<Mark>::new(), "");
        for (marks, text) in &pieces {
            let core = text.trim();
            // An address that stands for itself needs no marks.
            let marks: Vec<Mark> = marks
                .iter()
                .filter(|m| match m {
                    Mark::Link(u) => u != core && u.strip_prefix("mailto:") != Some(core),
                    Mark::Code => !core.contains('`'),
                    _ => true,
                })
                .cloned()
                .collect();
            let same = open.iter().zip(&marks).take_while(|(a, b)| a == b).count();
            while open.len() > same {
                close(&mut line, open.pop());
            }
            line.push_str(gap);
            for m in &marks[same..] {
                match m {
                    Mark::Link(_) => {
                        // "![" would be a picture.
                        if line.ends_with('!') {
                            line.insert(line.len() - 1, '\\');
                        }
                        line.push('[');
                    }
                    Mark::Bold => line.push_str("**"),
                    Mark::Italic => line.push('*'),
                    Mark::Strike => line.push_str("~~"),
                    Mark::Code => line.push('`'),
                }
            }
            open = marks;
            if open.contains(&Mark::Code) {
                line.push_str(core);
            } else {
                escape(&mut line, core, open.iter().any(|m| matches!(m, Mark::Link(_))));
            }
            gap = if text.ends_with(' ') { " " } else { "" };
        }
        while !open.is_empty() {
            close(&mut line, open.pop());
        }
        if self.heading > 0 {
            line.insert_str(0, &format!("{} ", "#".repeat(self.heading)));
        } else {
            line = unstarted(line, pieces[0].0.is_empty());
        }
        self.write(&line);
        self.ends = self.ends.max(1);
    }

    /// Puts out a line, inside the quotes and lists that are open.
    fn write(&mut self, line: &str) {
        let depth = self.quotes.min(DEEPEST);
        let quotes = "> ".repeat(depth);
        let between = std::mem::replace(&mut self.quoted, depth).min(depth);
        let ends = std::mem::take(&mut self.ends);
        if !self.out.is_empty() {
            self.out.push('\n');
            if ends > 1 {
                self.out.push_str(quotes[..between * 2].trim_end());
                self.out.push('\n');
            }
        }
        self.out.push_str(&quotes);
        let depth = self.lists.len().min(DEEPEST);
        let item = std::mem::take(&mut self.item);
        for (i, l) in self.lists.iter().take(depth).enumerate() {
            match l {
                Some(n) if item && i + 1 == depth => self.out.push_str(&format!("{n}. ")),
                Some(_) => self.out.push_str("   "),
                None if item && i + 1 == depth => self.out.push_str("- "),
                None => self.out.push_str("  "),
            }
        }
        self.out.push_str(line);
    }
}

fn close(line: &mut String, m: Option<Mark>) {
    match m {
        Some(Mark::Link(u)) => {
            line.push_str("](");
            for c in u.chars() {
                match c {
                    ' ' | '(' | ')' | '<' | '>' | '\\' => line.push_str(&format!("%{:02X}", c as u32)),
                    c if c.is_control() => {}
                    c => line.push(c),
                }
            }
            line.push(')');
        }
        Some(Mark::Bold) => line.push_str("**"),
        Some(Mark::Italic) => line.push('*'),
        Some(Mark::Strike) => line.push_str("~~"),
        Some(Mark::Code) => line.push('`'),
        None => {}
    }
}

/// Text that stays text: what would mark something up gets a backslash, and
/// nothing else, as people will see it.
fn escape(out: &mut String, text: &str, in_link: bool) {
    let brackets = in_link || text.contains("](");
    for word in text.split_inclusive(' ') {
        if word.starts_with("http://") || word.starts_with("https://") {
            out.push_str(word);
            continue;
        }
        let chars: Vec<char> = word.chars().collect();
        for (i, &c) in chars.iter().enumerate() {
            let (before, after) = (i.checked_sub(1).map(|i| chars[i]), chars.get(i + 1).copied());
            let letter = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
            let marks = match c {
                '\\' => after.is_some_and(|a| a.is_ascii_punctuation()),
                '`' => true,
                '*' => before.is_some() || after.is_some_and(|a| a != ' '),
                '_' => !(letter(before) && letter(after)),
                '[' | ']' => brackets,
                '<' => after.is_some_and(|a| a.is_ascii_alphabetic() || matches!(a, '/' | '!' | '?')),
                '&' => word[word.char_indices().nth(i).map_or(0, |x| x.0)..].contains(';'),
                '~' => after == Some('~') || before == Some('~'),
                _ => false,
            };
            if marks {
                out.push('\\');
            }
            out.push(c);
        }
    }
}

/// Keeps a line from starting a heading, a quote, a list or a rule.
fn unstarted(line: String, plain: bool) -> String {
    if !plain {
        return line;
    }
    if line == "--" {
        // Above a signature.
        return "-- ".into();
    }
    let rest = line.trim_start_matches(['-', '=', '_', '*', ' ']);
    let first = line.chars().next().unwrap_or(' ');
    let word = line.split(' ').next().unwrap_or_default();
    let digits = word.len() - word.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if digits > 0 && matches!(&word[digits..], "." | ")") {
        return format!("{}\\{}", &line[..digits], &line[digits..]);
    }
    let starts = (rest.is_empty() && matches!(first, '-' | '='))
        || first == '>'
        || matches!(word, "-" | "+" | "*")
        || (first == '#' && word.trim_start_matches('#').is_empty());
    if starts { format!("\\{line}") } else { line }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_formatting() {
        for (html, md) in [
            ("<p>Hi <b>Bo</b>,</p><p>see <a href='https://x.example/a(b)'>the  page</a>.<br>Bye</p>", "Hi **Bo**,\n\nsee [the page](https://x.example/a%28b%29).\nBye"),
            ("<div><b>bold </b><i>it</i> <b>a <i>b</i></b>c</div>", "**bold** *it* **a *b***c"),
            ("<ul><li>one</li><li><p>two</p><ol><li>in</li><li>side</li></ol></li></ul><p>after</p>", "- one\n- two\n  1. in\n  2. side\n\nafter"),
            ("<h2>Title <b>x</b></h2>text", "## Title x\n\ntext"),
            ("<p>He said:</p><blockquote><p>one</p><p>two</p></blockquote>me", "He said:\n\n> one\n>\n> two\n\nme"),
            ("a<pre>x  *y*\n\n  z\n</pre>b", "a\n\n```\nx  *y*\n\n  z\n```\n\nb"),
            ("<code>a_b*</code> <del>old</del><hr>x", "`a_b*` ~~old~~\n\n---\n\nx"),
            ("<a href='https://x.example/a_b'>https://x.example/a_b</a> <a href='mailto:a@x.example'>a@x.example</a>", "https://x.example/a_b a@x.example"),
            ("<a href='javascript:x'>no</a> <b>y</b>", "no **y**"),
            ("<b>Hi</b><div>a</div><div><br></div><div>b</div><div>-- </div><div>Alex</div>", "**Hi**\na\n\nb\n-- \nAlex"),
        ] {
            assert_eq!(markdown(html).as_deref(), Some(md), "{html}");
        }
    }

    #[test]
    fn text_stays_text() {
        for (html, md) in [
            ("<b>x</b><p>2 * 3 *4* snake_case _u_ a\\b</p>", "**x**\n\n2 * 3 \\*4\\* snake_case \\_u\\_ a\\b"),
            ("<b>x</b><p># no</p><p>- no</p><p>1. no</p><p>&gt; no</p><p>---</p><p>#tag 2027. -5</p>", "**x**\n\n\\# no\n\n\\- no\n\n1\\. no\n\n\\> no\n\n\\---\n\n#tag 2027. -5"),
            ("<b>x</b><p>[1] [a](b) &lt;b&gt; 1 &lt; 2 &amp;amp; A&amp;B</p>", "**x**\n\n\\[1\\] \\[a\\](b) \\<b> 1 < 2 \\&amp; A&B"),
            ("wow!<a href='https://x.example'>a</a>", "wow\\![a](https://x.example)"),
        ] {
            assert_eq!(markdown(html).as_deref(), Some(md), "{html}");
        }
        assert_eq!(markdown("<div style='white-space:pre-wrap'>a\n  b</div><p>c<br>d</p>"), None);
        // Never ends badly.
        for odd in ["<b><i></b>x</i></ul></li></pre></blockquote>", "<pre><pre>a</pre>", "<li>x", "<b>", ""] {
            let _ = markdown(odd);
        }
        assert!(markdown(&"<blockquote><ul><li><b>x".repeat(20_000)).is_some());
    }
}
