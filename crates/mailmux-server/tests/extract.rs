//! The attachment reader as the server runs it: a child process.

use std::io::Write;
use std::process::{Command, Output, Stdio};

fn run(kind: &str, file: &[u8]) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_mailmux"))
        .args(["extract-text", kind])
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let _ = c.stdin.take().unwrap().write_all(file);
    c.wait_with_output().unwrap()
}

/// A one-page PDF whose page runs `page`.
fn pdf(page: &str) -> Vec<u8> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".into(),
        format!("<< /Length {} >>\nstream\n{page}\nendstream", page.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".into(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut at = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        at.push(out.len());
        out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
    }
    let xref = out.len();
    out.extend(b"xref\n0 6\n0000000000 65535 f \n");
    for a in at {
        out.extend(format!("{a:010} 00000 n \n").bytes());
    }
    out.extend(format!("trailer << /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").bytes());
    out
}

#[test]
fn reads_a_pdf() {
    let ok = run("pdf", &pdf("BT /F1 12 Tf 72 720 Td (Fattura numero 4711) Tj ET"));
    assert!(ok.status.success());
    assert!(String::from_utf8_lossy(&ok.stdout).contains("Fattura numero 4711"), "{ok:?}");
    assert_eq!(run("text", b"plain words").stdout, b"plain words");
}

#[test]
fn bad_files_only_fail_the_child() {
    assert!(!run("pdf", b"%PDF-1.4 rubbish").status.success());
    assert!(!run("docx", b"PK\x03\x04 rubbish").status.success());
    assert!(!run("exe", b"x").status.success());
}
