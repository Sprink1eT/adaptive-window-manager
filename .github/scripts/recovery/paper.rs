//! A deterministic, local-only, three-page PDF fixture. No actions, external
//! assets, fonts, or pre-existing documents. Not linked into the reader.
use std::{fmt::Write, fs};
fn make() -> String {
    let mut out = String::from("%PDF-1.4\n");
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R 5 0 R 7 0 R] /Count 3 >>".to_string(),
    ];
    for k in 0..3 {
        let content_id = 4 + 2 * k;
        let mut drawing = String::from("0.1 0.3 0.45 rg 36 698 540 52 re f\n");
        for row in 0..12 {
            writeln!(
                drawing,
                "0.76 0.83 0.89 rg 36 {} 120 17 re f",
                644 - 46 * row
            )
            .unwrap();
            writeln!(
                drawing,
                "0.15 0.5 0.57 rg 185 {} {} 17 re f",
                644 - 46 * row,
                90 + (97 * row + 47 * k) % 288
            )
            .unwrap();
        }
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << >> /Contents {content_id} 0 R >>"));
        objects.push(format!(
            "<< /Length {} >>\nstream\n{drawing}endstream",
            drawing.len()
        ));
    }
    let mut xref = String::from("xref\n0 9\n0000000000 65535 f \n");
    for (i, text) in objects.iter().enumerate() {
        writeln!(xref, "{:010} 00000 n ", out.len()).unwrap();
        writeln!(out, "{} 0 obj\n{text}\nendobj", i + 1).unwrap();
    }
    let offset = out.len();
    writeln!(
        out,
        "{xref}trailer\n<< /Size 9 /Root 1 0 R >>\nstartxref\n{offset}\n%%EOF"
    )
    .unwrap();
    out
}
fn main() {
    fs::write(std::env::args_os().nth(1).expect("path"), make()).expect("fixture")
}
#[test]
fn offsets() {
    let doc = make();
    let (_, table) = doc.split_once("\nxref\n0 9\n").unwrap();
    for (i, row) in table.lines().skip(1).take(8).enumerate() {
        let offset = row[..10].parse::<usize>().unwrap();
        assert!(doc[offset..].starts_with(&format!("{} 0 obj\n", i + 1)));
    }
    let at = doc
        .split_once("\nstartxref\n")
        .unwrap()
        .1
        .lines()
        .next()
        .unwrap()
        .parse::<usize>()
        .unwrap();
    assert!(doc[at..].starts_with("xref\n"));
}
