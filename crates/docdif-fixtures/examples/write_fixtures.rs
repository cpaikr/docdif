//! Writes the public synthetic fixtures to a directory, for checks run
//! outside Rust (`scripts/check.py`).
//!
//! Usage: `cargo run -p docdif-fixtures --example write_fixtures -- DIR`

fn main() {
    let dir = std::env::args_os().nth(1).expect("usage: write_fixtures DIR");
    let dir = std::path::Path::new(&dir);
    std::fs::create_dir_all(dir).expect("creating the output directory");
    let fixtures = [
        ("basic.docx", docdif_fixtures::basic()),
        ("tracked.docx", docdif_fixtures::tracked()),
        ("notes.docx", docdif_fixtures::notes()),
        ("content.docx", docdif_fixtures::content(&docdif_fixtures::Content::default())),
        ("agreement.docx", docdif_fixtures::agreement()),
        ("macro.docm", docdif_fixtures::basic().macro_enabled()),
    ];
    for (name, doc) in fixtures {
        std::fs::write(dir.join(name), doc.to_bytes()).expect("writing a fixture");
    }
}
