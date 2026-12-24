//! Text out of attachments, for search: PDF, Office (old and new) and OpenDocument files
//! and plain text. These formats come from strangers and their parsers can
//! be made to crash, loop or eat memory, so each file is read by a child
//! process (`mailmux extract-text <kind>`) with a time and a memory limit
//! and an empty environment: at worst that file stays unsearchable.

use std::io::{Cursor, Read, Write};
use std::process::Stdio;
use std::time::Duration;

use quick_xml::events::Event;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::old_office;

/// Most text kept of one file, in bytes.
pub const MAX_TEXT: usize = 200_000;
/// Largest file read.
pub const MAX_FILE: usize = 25 << 20;
const TIME_LIMIT: Duration = Duration::from_secs(20);
const MEMORY_LIMIT: u64 = 1 << 30;
/// Most unpacked XML read from one Office file.
const MAX_XML: u64 = 100 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Pdf,
    Docx,
    Xlsx,
    Pptx,
    Odf,
    Doc,
    Xls,
    Ppt,
    Text,
}

impl Kind {
    const ALL: [(Kind, &'static str); 9] = [
        (Kind::Pdf, "pdf"),
        (Kind::Docx, "docx"),
        (Kind::Xlsx, "xlsx"),
        (Kind::Pptx, "pptx"),
        (Kind::Odf, "odf"),
        (Kind::Doc, "doc"),
        (Kind::Xls, "xls"),
        (Kind::Ppt, "ppt"),
        (Kind::Text, "text"),
    ];

    fn name(self) -> &'static str {
        Self::ALL.iter().find(|(k, _)| *k == self).map_or("", |(_, n)| n)
    }

    /// By file name first: many senders label everything octet-stream.
    pub fn of(filename: Option<&str>, content_type: &str) -> Option<Kind> {
        let ext = filename.and_then(|f| f.rsplit_once('.')).map(|(_, e)| e.trim().to_ascii_lowercase());
        match ext.as_deref() {
            Some("pdf") => return Some(Kind::Pdf),
            Some("docx" | "docm") => return Some(Kind::Docx),
            Some("xlsx" | "xlsm") => return Some(Kind::Xlsx),
            Some("pptx" | "pptm") => return Some(Kind::Pptx),
            Some("odt" | "ods" | "odp") => return Some(Kind::Odf),
            Some("doc" | "dot") => return Some(Kind::Doc),
            Some("xls" | "xlt") => return Some(Kind::Xls),
            Some("ppt" | "pps" | "pot") => return Some(Kind::Ppt),
            Some("txt" | "csv" | "tsv" | "md" | "log") => return Some(Kind::Text),
            _ => {}
        }
        match content_type.to_ascii_lowercase().as_str() {
            "application/pdf" => Some(Kind::Pdf),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => Some(Kind::Docx),
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => Some(Kind::Xlsx),
            "application/vnd.openxmlformats-officedocument.presentationml.presentation" => Some(Kind::Pptx),
            t if t.starts_with("application/vnd.oasis.opendocument.") => Some(Kind::Odf),
            "application/msword" => Some(Kind::Doc),
            "application/vnd.ms-excel" => Some(Kind::Xls),
            "application/vnd.ms-powerpoint" => Some(Kind::Ppt),
            "text/plain" | "text/csv" | "text/markdown" if filename.is_some() => Some(Kind::Text),
            _ => None,
        }
    }
}

/// The text of `file`, read in a child process. None when it has none, or
/// could not be read within the limits.
pub async fn text(kind: Kind, file: &[u8]) -> Option<String> {
    if file.is_empty() || file.len() > MAX_FILE {
        return None;
    }
    let out = in_child(&[kind.name().as_ref()], file, MAX_TEXT + 4, TIME_LIMIT).await?;
    let text = String::from_utf8_lossy(&out).trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// What `extract-text <args>` writes, at most `max` bytes of it, given
/// `file`. None when it fails or takes longer than `time`.
pub async fn in_child(args: &[&std::ffi::OsStr], file: &[u8], max: usize, time: Duration) -> Option<Vec<u8>> {
    // This very binary, also after an upgrade replaced the file.
    let exe = if cfg!(target_os = "linux") { "/proc/self/exe".into() } else { std::env::current_exe().ok()? };
    let mut child = tokio::process::Command::new(exe)
        .arg("extract-text")
        .args(args)
        .env_clear()
        // Tesseract: one thread, not all of them.
        .env("OMP_THREAD_LIMIT", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| tracing::warn!(error = %e, "cannot start the attachment reader"))
        .ok()?;
    let (mut stdin, stdout) = (child.stdin.take()?, child.stdout.take()?);
    let work = async {
        let mut out = Vec::new();
        let mut limited = stdout.take(max as u64);
        let feed = async {
            // Fails when the child gives up early; its exit status says so.
            let _ = stdin.write_all(file).await;
            drop(stdin);
        };
        let (_, read) = tokio::join!(feed, limited.read_to_end(&mut out));
        read.ok()?;
        child.wait().await.ok()?.success().then_some(out)
    };
    tokio::time::timeout(time, work).await.ok()?
}

/// The child: file on stdin, text on stdout. Runs before anything else of
/// the server starts.
pub fn child(kind: Option<&str>) -> anyhow::Result<()> {
    if kind == Some("run") {
        return run_limited(std::env::args_os().skip(3).collect());
    }
    let kind = Kind::ALL.iter().find(|(_, n)| Some(*n) == kind).map(|(k, _)| *k).ok_or_else(|| anyhow::anyhow!("unknown kind"))?;
    limit_self(TIME_LIMIT)?;
    let mut file = Vec::new();
    std::io::stdin().take(MAX_FILE as u64 + 1).read_to_end(&mut file)?;
    let text = read(kind, &file)?;
    std::io::stdout().write_all(clip(&text, MAX_TEXT).as_bytes())?;
    Ok(())
}

fn limit_self(time: Duration) -> anyhow::Result<()> {
    use rustix::process::{setrlimit, Resource, Rlimit};
    let limit = |n| Rlimit { current: Some(n), maximum: Some(n) };
    setrlimit(Resource::As, limit(MEMORY_LIMIT))?;
    setrlimit(Resource::Cpu, limit(time.as_secs()))?;
    setrlimit(Resource::Core, limit(0))?;
    Ok(())
}

/// Becomes the program named in the arguments, which keeps the limits, and
/// lets everything else on the machine go first.
#[cfg(unix)]
fn run_limited(args: Vec<std::ffi::OsString>) -> anyhow::Result<()> {
    use std::os::unix::process::CommandExt;
    let (program, rest) = args.split_first().ok_or_else(|| anyhow::anyhow!("no program"))?;
    limit_self(crate::ocr::TIME_LIMIT)?;
    let _ = rustix::process::nice(15);
    Err(std::process::Command::new(program).args(rest).exec().into())
}

#[cfg(not(unix))]
fn run_limited(_: Vec<std::ffi::OsString>) -> anyhow::Result<()> {
    anyhow::bail!("not on this system")
}

/// The start of `s`, at most `max` bytes.
pub fn clip(s: &str, max: usize) -> &str {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn read(kind: Kind, file: &[u8]) -> anyhow::Result<String> {
    Ok(match kind {
        Kind::Pdf => pdf_extract::extract_text_from_mem(file)?,
        Kind::Text => plain(file),
        // Some programs write the new format under the old name.
        Kind::Doc | Kind::Xls | Kind::Ppt if file.starts_with(b"PK") => read(
            match kind {
                Kind::Doc => Kind::Docx,
                Kind::Xls => Kind::Xlsx,
                _ => Kind::Pptx,
            },
            file,
        )?,
        Kind::Doc => old_office::doc(file)?,
        Kind::Xls => old_office::xls(file)?,
        Kind::Ppt => old_office::ppt(file)?,
        Kind::Docx => office(file, |n| {
            n.strip_prefix("word/").is_some_and(|n| {
                n == "document.xml" || ["header", "footer", "footnotes", "endnotes", "comments"].iter().any(|p| n.starts_with(p))
            })
        })?,
        Kind::Pptx => office(file, |n| n.starts_with("ppt/slides/slide") || n.starts_with("ppt/notesSlides/notesSlide"))?,
        Kind::Xlsx => office(file, |n| n == "xl/sharedStrings.xml" || n.starts_with("xl/worksheets/sheet"))?,
        Kind::Odf => office(file, |n| n == "content.xml")?,
    })
}

fn plain(file: &[u8]) -> String {
    let utf16 = |b: &[u8], f: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b.as_chunks::<2>().0.iter().map(|c| f(*c)).collect::<Vec<_>>());
    match file {
        [0xff, 0xfe, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ => match std::str::from_utf8(file) {
            Ok(s) => s.to_string(),
            // Latin-1, near enough to Windows-1252 for words.
            Err(_) => file.iter().map(|&b| b as char).collect(),
        },
    }
}

/// Text of the XML parts of a zipped document that `wanted` picks.
fn office(file: &[u8], wanted: impl Fn(&str) -> bool) -> anyhow::Result<String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(file))?;
    let mut names: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok())
        .filter(|n| n.ends_with(".xml") && wanted(n))
        .map(|n| n.into_owned())
        .collect();
    names.sort();
    let mut out = String::new();
    let mut left = MAX_XML;
    for n in names {
        let mut xml = Vec::new();
        zip.by_name(&n)?.take(left).read_to_end(&mut xml)?;
        left -= xml.len() as u64;
        // A damaged part keeps the text before the damage.
        let _ = xml_text(&xml, n == "content.xml", &mut out);
        if out.len() >= MAX_TEXT || left == 0 {
            break;
        }
    }
    Ok(out)
}

/// Appends the text of one part. Office formats keep it in `t` elements
/// (and numbers of a sheet in `v`); OpenDocument (`all`) has it anywhere.
fn xml_text(xml: &[u8], all: bool, out: &mut String) -> anyhow::Result<()> {
    let mut r = quick_xml::Reader::from_reader(xml);
    r.config_mut().check_end_names = false;
    let mut on = false;
    let mut shared = false;
    let mut buf = Vec::new();
    while out.len() < MAX_TEXT {
        match r.read_event_into(&mut buf)? {
            Event::Start(e) => match e.local_name().as_ref() {
                "t" => on = true,
                // A cell of type "s" holds an index into the shared strings.
                "c" => shared = e.try_get_attribute("t")?.is_some_and(|a| &*a.value == "s"),
                "v" => on = !shared,
                _ => {}
            },
            Event::End(e) => match e.local_name().as_ref() {
                "t" | "v" => on = false,
                // Words may be split over runs; paragraphs and cells end them.
                "p" | "h" | "si" | "c" | "table-cell" => out.push('\n'),
                _ => {}
            },
            Event::Empty(e) if matches!(e.local_name().as_ref(), "tab" | "br" | "s" | "line-break") => out.push(' '),
            Event::Text(t) if on || all => out.push_str(&t),
            Event::GeneralRef(g) if on || all => {
                if let Some(c) = g.resolve_char_ref()? {
                    out.push(c);
                } else {
                    out.push(match &*g { "amp" => '&', "lt" => '<', "gt" => '>', "quot" => '"', "apos" => '\'', _ => ' ' });
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zipped(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (n, x) in parts {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(x.as_bytes()).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    #[test]
    fn office_files() {
        let docx = zipped(&[
            ("word/document.xml", "<w:document xmlns:w='w'><w:p><w:r><w:t>Con</w:t></w:r><w:r><w:t>tratto &amp; caff&#232;</w:t></w:r></w:p><w:p><w:instrText>HIDDEN</w:instrText><w:t>due</w:t></w:p></w:document>"),
            ("word/styles.xml", "<w:t>style</w:t>"),
        ]);
        assert_eq!(read(Kind::Docx, &docx).unwrap(), "Contratto & caffè\ndue\n");
        let xlsx = zipped(&[
            ("xl/sharedStrings.xml", "<sst><si><t>Fattura</t></si><si><t>Totale</t></si></sst>"),
            ("xl/worksheets/sheet1.xml", "<sheetData><c t='s'><v>1</v></c><c><v>1250.5</v></c></sheetData>"),
        ]);
        assert_eq!(read(Kind::Xlsx, &xlsx).unwrap().split_whitespace().collect::<Vec<_>>(), ["Fattura", "Totale", "1250.5"]);
        let odt = zipped(&[("content.xml", "<o:text xmlns:o='o'><o:p>Verbale<o:s/>di <o:span>riunione</o:span></o:p></o:text>")]);
        assert_eq!(read(Kind::Odf, &odt).unwrap(), "Verbale di riunione\n");
        assert!(read(Kind::Docx, b"not a zip").is_err());
        assert_eq!(read(Kind::Doc, &docx).unwrap(), "Contratto & caffè\ndue\n");
    }

    #[test]
    fn kinds_and_plain_text() {
        assert_eq!(Kind::of(Some("Fattura 12.PDF"), "application/octet-stream"), Some(Kind::Pdf));
        assert_eq!(Kind::of(None, "application/pdf"), Some(Kind::Pdf));
        assert_eq!(Kind::of(Some("photo.jpg"), "image/jpeg"), None);
        assert_eq!(plain(b"citt\xe0"), "città");
        assert_eq!(plain(&[0xff, 0xfe, b'o', 0, b'k', 0]), "ok");
        assert_eq!(clip("èè", 3), "è");
    }
}
