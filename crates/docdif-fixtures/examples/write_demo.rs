//! Writes two versions of an invented contract that differ in most of the
//! ways docdif reports: the files the skill's evals ask about
//! (`skills/docdif/evals/`), and a pair for looking at the HTML report.
//!
//! Usage: `cargo run -p docdif-fixtures --example write_demo -- DIR`

use docdif_fixtures::{
    HeaderType, RawDocument, field_runs, notes_xml, numbered, numbered_document, paragraph, run, styled, table,
};

/// What differs between the versions besides whole clauses.
struct Version {
    payment_days: &'static str,
    rebinding: &'static str,
    footnote: &'static str,
    header: &'static str,
    /// The list level of the clause on photographs.
    photograph_level: u8,
    /// The runs of the clause limiting damages.
    damages: String,
    /// The cached result of the cross-reference to the confidentiality
    /// article, whose number an inserted article moves.
    confidentiality: &'static str,
}

/// A paragraph of `runs` in the list of clauses, at `level`.
fn clause(level: u8, runs: &str) -> String {
    let empty = run("");
    let numbered = numbered(1, level, "");
    assert!(numbered.contains(&empty), "a numbered paragraph holds one run");
    numbered.replace(&empty, runs)
}

fn contract(v: &Version, warranty: &[String], late: (&str, &str), subcontract: &str) -> RawDocument {
    let blocks = [
        styled("Heading1", "제본 용역계약서"),
        paragraph("한빛도서관(이하 \"도서관\")과 등불제본소(이하 \"제본소\")는 다음과 같이 계약한다."),
        styled("Heading2", "용역의 범위"),
        numbered(1, 1, "제본소는 도서관이 지정한 참고자료의 제본을 수선한다."),
        numbered(1, 2, "수선할 자료의 목록은 매월 첫째 주에 도서관이 정한다."),
        numbered(1, v.photograph_level, "제본소는 수선 전후의 상태를 사진으로 남긴다."),
        subcontract.to_owned(),
        styled("Heading2", "대금"),
        clause(
            1,
            &format!(
                r#"{}<w:r><w:footnoteReference w:id="1"/></w:r>"#,
                run(&format!("도서관은 청구서를 받은 날부터 {} 이내에 아래 대금을 지급한다.", v.payment_days))
            ),
        ),
        table(&[&["항목", "단가(원)"], &["재제본", v.rebinding], &["표지 세척", "40,000"]]),
        late.0.to_owned(),
        warranty.concat(),
        styled("Heading2", "비밀유지"),
        numbered(1, 1, "제본소는 업무상 알게 된 이용자 정보를 누설하지 않는다."),
        styled("Heading2", "손해배상"),
        clause(1, &v.damages),
        clause(
            1,
            &[
                run("비밀유지 의무(제"),
                field_runs(r"REF _Ref20260302 \r \h", v.confidentiality),
                run("조)를 어긴 경우에는 한도를 두지 않는다."),
            ]
            .concat(),
        ),
        late.1.to_owned(),
        styled("Heading2", "계약기간"),
        numbered(1, 1, "계약기간은 서명한 날부터 1년으로 한다."),
    ]
    .concat();
    numbered_document(&blocks)
        .footnotes(&notes_xml("footnote", &[("1", v.footnote)]))
        .header(HeaderType::Default, &paragraph(v.header))
        .footer(HeaderType::Default, &format!("<w:p>{}</w:p>", field_runs("PAGE", "1")))
}

fn main() {
    let dir = std::env::args_os().nth(1).expect("usage: write_demo DIR");
    let dir = std::path::Path::new(&dir);
    std::fs::create_dir_all(dir).expect("creating the output directory");
    let late = numbered(1, 1, "지급이 늦으면 늦은 날마다 미지급액의 0.05퍼센트를 더한다.");
    let v1 = contract(
        &Version {
            payment_days: "30일",
            rebinding: "120,000",
            footnote: "대금에는 부가가치세가 포함되어 있다.",
            header: "초안 1차",
            photograph_level: 2,
            damages: run("제본소의 손해배상 책임은 계약금액을 한도로 한다."),
            confidentiality: "3",
        },
        &[],
        (&late, ""),
        &numbered(1, 1, "제본소는 도서관의 동의 없이 용역을 재위탁하지 않는다."),
    );
    // The second version still carries one edit as a tracked change.
    let by = r#"w:author="검토자" w:date="2026-03-09T09:00:00Z""#;
    let damages = format!(
        r#"{}<w:del w:id="1" {by}><w:r><w:delText>계약금액을</w:delText></w:r></w:del><w:ins w:id="2" {by}>{}</w:ins>{}"#,
        run("제본소의 손해배상 책임은 "),
        run("계약금액의 두 배를"),
        run(" 한도로 한다.")
    );
    let v2 = contract(
        &Version {
            payment_days: "45일",
            rebinding: "135,000",
            footnote: "대금에는 부가가치세가 포함되어 있지 않다.",
            header: "초안 2차",
            photograph_level: 1,
            damages,
            confidentiality: "4",
        },
        &[styled("Heading2", "하자보수"), numbered(1, 1, "제본소는 인도 후 6개월 안에 발견된 하자를 무상으로 고친다.")],
        ("", &late),
        "",
    )
    .comments(&format!(
        r#"<w:comment w:id="0" {by} w:initials="R">{}</w:comment>"#,
        paragraph("기간을 다시 확인할 것")
    ));
    for (name, doc) in [("contract-v1.docx", v1), ("contract-v2.docx", v2)] {
        std::fs::write(dir.join(name), doc.to_bytes()).expect("writing a contract");
    }
}
