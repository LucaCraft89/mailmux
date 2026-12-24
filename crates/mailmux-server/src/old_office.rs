//! Text of Word, Excel and PowerPoint files from before 2007 (.doc, .xls,
//! .ppt), for search. Runs in the limited child process of `extract.rs`.
//! Microsoft publishes the formats as [MS-DOC], [MS-XLS] and [MS-PPT].

use std::io::{Cursor, Read};

use anyhow::{ensure, Context};
use calamine::{Data, Reader};

use crate::extract::{MAX_FILE, MAX_TEXT};

fn stream(file: &[u8], name: &str) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::new();
    cfb::CompoundFile::open(Cursor::new(file))?.open_stream(name)?.take(MAX_FILE as u64).read_to_end(&mut out)?;
    Ok(out)
}

fn u16_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?) as usize)
}

fn u32_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize)
}

fn utf16(b: &[u8]) -> String {
    encoding_rs::UTF_16LE.decode_without_bom_handling(b).0.into_owned()
}

fn western(b: &[u8]) -> String {
    encoding_rs::WINDOWS_1252.decode_without_bom_handling(b).0.into_owned()
}

/// Word 97 to 2003.
pub fn doc(file: &[u8]) -> anyhow::Result<String> {
    let main = stream(file, "WordDocument")?;
    ensure!(u16_at(&main, 0) == Some(0xa5ec), "not a Word 97 file");
    let flags = u16_at(&main, 0x0a).context("cut short")?;
    ensure!(flags & 0x0100 == 0, "encrypted");
    let table = stream(file, if flags & 0x0200 != 0 { "1Table" } else { "0Table" })?;
    let at = u32_at(&main, 0x01a2).context("cut short")?;
    let len = u32_at(&main, 0x01a6).context("cut short")?;
    let pieces = piece_table(table.get(at..at.saturating_add(len)).context("no piece table")?).context("no piece table")?;
    Ok(clean(&pieces_text(&main, pieces)))
}

/// Skips the formatting stored before the table of text pieces.
fn piece_table(mut clx: &[u8]) -> Option<&[u8]> {
    loop {
        match clx.first()? {
            1 => clx = clx.get(3 + u16_at(clx, 1)?..)?,
            2 => return clx.get(5..5usize.checked_add(u32_at(clx, 1)?)?),
            _ => return None,
        }
    }
}

/// The table is n+1 character positions, then n descriptors of 8 bytes that
/// say where in the main stream each piece is.
fn pieces_text(main: &[u8], table: &[u8]) -> String {
    let n = table.len().saturating_sub(4) / 12;
    let mut out = String::new();
    for i in 0..n {
        let (Some(from), Some(to), Some(fc)) = (u32_at(table, i * 4), u32_at(table, i * 4 + 4), u32_at(table, (n + 1) * 4 + i * 8 + 2)) else { break };
        let chars = to.saturating_sub(from);
        let start = fc & 0x3fff_ffff;
        // Bit 30: one byte per character, and the offset is doubled.
        let (start, len) = if fc & 0x4000_0000 != 0 { (start / 2, chars) } else { (start, chars.saturating_mul(2)) };
        let Some(rest) = main.get(start..) else { continue };
        let bytes = &rest[..len.min(rest.len())];
        out.push_str(&if fc & 0x4000_0000 != 0 { western(bytes) } else { utf16(bytes) });
        if out.len() >= 2 * MAX_TEXT {
            break;
        }
    }
    out
}

/// Drops the instructions of fields (a link's address, "PAGE") but keeps
/// what they show, and turns Word's control characters into white space.
fn clean(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    // One entry per open field: whether its instructions are still running.
    let mut fields: Vec<bool> = Vec::new();
    for c in s.chars() {
        match c {
            '\x13' => fields.push(true),
            '\x14' => {
                if let Some(f) = fields.last_mut() {
                    *f = false;
                }
            }
            '\x15' => {
                fields.pop();
            }
            _ if fields.contains(&true) => {}
            '\x07' | '\x0b' | '\x0c' | '\r' => out.push('\n'),
            // Optional and non-breaking hyphens.
            '\x1f' => {}
            '\x1e' => out.push('-'),
            c if c.is_control() && c != '\n' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// Excel 5 to 2003.
pub fn xls(file: &[u8]) -> anyhow::Result<String> {
    let mut book = calamine::Xls::new(Cursor::new(file))?;
    let mut out = String::new();
    for name in book.sheet_names() {
        out.push_str(&name);
        out.push('\n');
        // A damaged sheet does not hide the others.
        let Ok(sheet) = book.worksheet_range(&name) else { continue };
        for (_, _, cell) in sheet.used_cells() {
            if !matches!(cell, Data::Empty | Data::Error(_)) {
                out.push_str(&cell.to_string());
                out.push('\n');
            }
            if out.len() >= MAX_TEXT {
                return Ok(out);
            }
        }
    }
    Ok(out)
}

/// PowerPoint 97 to 2003: records with an 8 byte header, nested in
/// containers. Going into a container is just reading on after its header.
pub fn ppt(file: &[u8]) -> anyhow::Result<String> {
    let s = stream(file, "PowerPoint Document")?;
    let mut out = String::new();
    let mut at = 0usize;
    while let (Some(head), Some(kind), Some(len)) = (u16_at(&s, at), u16_at(&s, at + 2), u32_at(&s, at + 4)) {
        at += 8;
        // A master only holds "Click to edit title".
        if head & 0xf == 0xf && kind != 0x03f8 {
            continue;
        }
        let end = at.saturating_add(len).min(s.len());
        match kind {
            0x0fa0 => out.push_str(&clean(&utf16(&s[at..end]))),
            // The low byte of each UTF-16 character.
            0x0fa8 => out.push_str(&clean(&s[at..end].iter().map(|&b| b as char).collect::<String>())),
            _ => {
                at = end;
                continue;
            }
        }
        out.push('\n');
        if out.len() >= MAX_TEXT {
            break;
        }
        at = end;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Both written by LibreOffice.
    const DOC: &[u8] = include_bytes!("../testdata/a.doc");
    const XLS: &[u8] = include_bytes!("../testdata/b.xls");

    #[test]
    fn word() {
        let t = doc(DOC).unwrap();
        for w in ["Contratto zanzibar caffè € 45\n", "Riga 59: la fornitura", "Łódź Ηλλάς collegamento", "uno\ndue\n"] {
            assert!(t.contains(w), "{w}: {t}");
        }
        assert!(!t.contains("hidden.example"));
    }

    #[test]
    fn excel() {
        let t = xls(XLS).unwrap();
        for w in ["zanzibar caffè\n1250.5\n", "Łódź", "voce 399 descrizione articolo numero 2793\n399\n", "ultima pappagallo"] {
            assert!(t.contains(w), "{w}");
        }
    }

    #[test]
    fn powerpoint() {
        let rec = |head: u16, kind: u16, body: &[u8]| [&head.to_le_bytes()[..], &kind.to_le_bytes(), &(body.len() as u32).to_le_bytes(), body].concat();
        let wide: Vec<u8> = "Riunione €\rdue".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let master = rec(0xf, 0x03f8, &rec(0, 0x0fa8, b"Click to edit"));
        let slide = rec(0xf, 0x03ee, &[master, rec(0, 0x0fa0, &wide), rec(0, 0x03f0, b"skip"), rec(0, 0x0fa8, b"caff\xe8")].concat());
        let mut f = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
        std::io::Write::write_all(&mut f.create_stream("PowerPoint Document").unwrap(), &slide).unwrap();
        assert_eq!(ppt(&f.into_inner().into_inner()).unwrap(), "Riunione €\ndue\ncaffè\n");
    }

    /// Damage gives an error or less text. The child process would contain a
    /// panic too, but then the file loses the text that could be read.
    #[test]
    fn damaged() {
        assert!(doc(b"no").is_err() && xls(b"no").is_err() && ppt(b"no").is_err());
        assert!(doc(XLS).is_err() && ppt(DOC).is_err());
        let main = stream(DOC, "WordDocument").unwrap();
        pieces_text(&main, &[0xff; 40]);
        assert!(piece_table(&[1, 0xff, 0xff]).is_none() && piece_table(&[2, 0xff, 0xff, 0xff, 0xff]).is_none());
        for i in (0..DOC.len()).step_by(37) {
            let mut d = DOC.to_vec();
            d[i] ^= 0xff;
            let _ = doc(&d);
        }
    }
}
