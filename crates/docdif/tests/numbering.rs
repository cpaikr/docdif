//! The labels of numbered paragraphs. Every expected label here is what
//! Word 16's `ListFormat.ListString` gave for the same lists on 2026-12-13
//! (TODO.md "Verification"), but where a test says otherwise.

use docdif::ErrorCode;
use docdif::docx::model::{Block, Document, Paragraph, Start, View, all_paragraphs};
use docdif::docx::read_bytes;
use docdif_fixtures::{
    HeaderType, RawDocument, agreement, escape, list_level as lvl, number_properties as num_pr, numbered, paragraph,
    run,
};

const BY: &str = r#"w:id="1" w:author="Reviewer" w:date="2026-01-05T09:00:00Z""#;
const PAGE: &str = r#"<w:pgSz w:w="11906" w:h="16838"/>"#;

fn read(doc: &RawDocument, view: View) -> Document {
    read_bytes(doc.to_bytes(), view).unwrap()
}

/// Each paragraph's text and label.
fn labelled(blocks: &[Block]) -> Vec<(String, String)> {
    all_paragraphs(blocks).iter().map(|p| (p.text.clone(), p.label().to_owned())).collect()
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected.iter().map(|(t, l)| ((*t).to_owned(), (*l).to_owned())).collect()
}

/// The labels of a body, table cells included.
fn labels(body: &str, numbering: &str, styles: &str) -> Vec<String> {
    let normal = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#;
    let doc = RawDocument::new(body).numbering(numbering).styles(&format!("{normal}{styles}"));
    labelled(&read(&doc, View::Accept).body).into_iter().map(|(_, label)| label).collect()
}

/// Paragraphs of lists and levels written `1:0 1:1`.
fn sequence(s: &str) -> String {
    s.split_whitespace()
        .map(|t| {
            let (num, level) = t.split_once(':').unwrap();
            numbered(num.parse().unwrap(), level.parse().unwrap(), t)
        })
        .collect()
}

fn abstract_num(id: u32, levels: &[String]) -> String {
    format!(
        r#"<w:abstractNum w:abstractNumId="{id}"><w:multiLevelType w:val="multilevel"/>{}</w:abstractNum>"#,
        levels.concat()
    )
}

fn num(id: u32, abstract_id: u32, overrides: &str) -> String {
    format!(r#"<w:num w:numId="{id}"><w:abstractNumId w:val="{abstract_id}"/>{overrides}</w:num>"#)
}

/// List 1 over an abstract list of `levels`.
fn list(levels: &[String]) -> String {
    [abstract_num(0, levels), num(1, 0, "")].concat()
}

/// A `w:startOverride` at `level`.
fn start(level: u8, at: i64) -> String {
    over(level, &format!(r#"<w:startOverride w:val="{at}"/>"#))
}

/// A `w:lvlOverride` holding `xml`.
fn over(level: u8, xml: &str) -> String {
    format!(r#"<w:lvlOverride w:ilvl="{level}">{xml}</w:lvlOverride>"#)
}

/// `level` starting at `at`, with `xml` before its text.
fn with(level: &str, at: i64, xml: &str) -> String {
    level
        .replace(r#"<w:start w:val="1"/>"#, &format!(r#"<w:start w:val="{at}"/>"#))
        .replace("<w:lvlText", &format!("{xml}<w:lvlText"))
}

fn one() -> String {
    lvl(0, "decimal", "%1")
}

fn two() -> String {
    lvl(1, "decimal", "%1.%2")
}

fn three() -> String {
    lvl(2, "decimal", "%1.%2.%3")
}

/// Three decimal levels: 1, 1.1, 1.1.1.
fn decimals() -> String {
    abstract_num(0, &[one(), two(), three()])
}

/// Checks the labels (`_` for none) of a `sequence`.
#[track_caller]
fn check(body: &str, numbering: &str, expected: &str) {
    let expected: Vec<&str> = expected.split(' ').map(|l| if l == "_" { "" } else { l }).collect();
    assert_eq!(labels(&sequence(body), numbering, ""), expected);
}

#[test]
fn lists_over_one_abstract_list_share_its_count() {
    let shared = [decimals(), num(1, 0, ""), num(2, 0, "")].concat();
    check("1:0 1:0 2:0 2:1 1:1 1:0 2:0", &shared, "1 2 3 3.1 3.2 4 5");
    let other = decimals().replace(r#"Id="0""#, r#"Id="1""#);
    let apart = [decimals(), other, num(1, 0, ""), num(2, 1, "")].concat();
    check("1:0 2:0 1:1 2:0 1:1", &apart, "1 1 1.1 2 1.2");
}

#[test]
fn a_start_override_restarts_the_shared_count_once() {
    let second = |overrides: &str| [decimals(), num(1, 0, ""), num(2, 0, overrides)].concat();
    check("1:0 1:0 2:0 2:0 1:0 2:0 1:0", &second(&start(0, 1)), "1 2 1 2 3 4 5");
    let five = [decimals(), num(1, 0, ""), num(2, 0, &start(0, 5)), num(3, 0, &start(0, 5))].concat();
    check("2:0 2:0 1:0 2:1 2:0 3:0 2:0 3:0", &five, "5 6 7 7.1 8 5 6 7");
    check(
        "1:0 1:1 1:1 2:1 2:1 1:1 1:0 2:1 2:1 1:0 1:1",
        &second(&start(1, 4)),
        "1 1.1 1.2 1.4 1.5 1.6 2 2.1 2.2 3 3.1",
    );
    // Every level overridden, as Word writes a restarted list: the first
    // paragraph uses all of them up.
    let every: String = (0..9).map(|l| start(l, 1)).collect();
    check("1:0 1:1 2:1 2:1 2:0 2:1 1:0 1:1 2:1", &second(&every), "1 1.1 1.1 1.2 2 2.1 3 3.1 3.2");
    // A paragraph at a level not overridden uses up nothing.
    check("1:0 1:0 2:1 2:0 2:1 2:0", &second(&start(0, 1)), "1 2 2.1 1 1.1 2");
    // Levels cleared by this list start again where it says.
    let both = [start(0, 7), start(1, 4)].concat();
    check("1:0 1:0 1:1 1:2 2:0 2:1 2:1", &second(&both), "1 2 2.1 2.1.1 7 7.4 7.5");
    // A list that begins below its first level shows that level's own
    // start, and goes on from the overridden one.
    check("2:1 2:1 2:0 2:1", &second(&both), "1.4 1.5 8 8.4");
    let far = [decimals(), num(1, 0, &start(0, i64::from(i32::MAX))), num(2, 0, &start(0, -5))].concat();
    check("1:0 1:0 2:0", &far, "2147483647 _ -5");
}

#[test]
fn abstract_lists_with_one_nsid_are_one_list() {
    let nsid = |id: u32, text: &str| {
        abstract_num(id, &[lvl(0, "decimal", text)])
            .replace("<w:multiLevelType", r#"<w:nsid w:val="1A2B3C4D"/><w:multiLevelType"#)
    };
    // Both count together, and the first's definition holds.
    let numbering = [nsid(0, "%1"), nsid(1, "(%1)"), num(1, 0, ""), num(2, 1, "")].concat();
    check("1:0 1:0 2:0 1:0", &numbering, "1 2 3 4");
}

#[test]
fn levels_restart_after_the_levels_above_unless_told_otherwise() {
    let restart = |n: u8| format!(r#"<w:lvlRestart w:val="{n}"/>"#);
    check("1:0 1:1 1:1 1:0 1:1 1:0 1:1", &list(&[one(), with(&two(), 1, &restart(0))]), "1 1.1 1.2 2 2.3 3 3.4");
    check(
        "1:0 1:1 1:2 1:2 1:1 1:2 1:0 1:2 1:1 1:2",
        &list(&[one(), two(), with(&three(), 1, &restart(1))]),
        "1 1.1 1.1.1 1.1.2 1.2 1.2.3 2 2.1.1 2.2 2.2.2",
    );
    // Naming the level just above is the default, which Word does not
    // write: it shows nothing for such a level, though it counts.
    let odd = list(&[one(), with(&two(), 1, &restart(1)), three()]);
    check("1:0 1:1 1:2 1:2 1:1 1:0", &odd, "1 _ 1..1 1..2 _ 2");
    // Levels passed over count as started.
    check("1:0 1:2 1:2 1:1 1:2 1:0", &list(&[one(), two(), three()]), "1 1.1.1 1.1.2 1.2 1.2.1 2");
    let late = list(&[with(&one(), 5, ""), with(&two(), 3, ""), with(&three(), 7, "")]);
    check("1:2 1:1 1:1 1:0 1:0 1:2 1:1", &late, "5.3.7 5.4 5.5 6 7 7.3.7 7.4");
}

#[test]
fn a_replaced_level_counts_in_the_same_list() {
    let replaced = with(&lvl(0, "lowerLetter", "(%1)"), 5, "");
    let second = |xml: &str| [decimals(), num(1, 0, ""), num(2, 0, &over(0, xml))].concat();
    check("1:0 1:0 2:0 2:0 1:0 2:0", &second(&replaced), "1 2 (c) (d) 5 (f)");
    // The level's own start wins over the override's.
    let restarted = second(&format!(r#"<w:startOverride w:val="3"/>{replaced}"#));
    check("1:0 1:0 2:0 2:0 1:0 2:0", &restarted, "1 2 (e) (f) 7 (h)");
    // Levels below show its number in its format.
    check("2:0 2:1 1:1", &second(&lvl(0, "upperRoman", "(%1)")), "(I) I.1 1.2");
}

#[test]
fn a_level_shows_each_number_in_its_own_format_or_all_in_decimal() {
    let legal = "<w:isLgl/>";
    let articles = list(&[
        lvl(0, "upperRoman", "Art-%1"),
        with(&lvl(1, "decimalZero", "%1.%2"), 1, legal),
        with(&lvl(2, "lowerLetter", "%1.%2.%3"), 1, legal),
        lvl(3, "lowerLetter", "%1.%2.%3.%4"),
    ]);
    check("1:0 1:1 1:2 1:0 1:1 1:3", &articles, "Art-I 1.01 1.01.1 Art-II 2.01 II.01.a.a");
    let korean = list(&[lvl(0, "decimal", "제%1조"), lvl(1, "decimalEnclosedCircle", "%2"), lvl(2, "ganada", "%3.")]);
    check("1:0 1:1 1:1 1:2 1:0", &korean, "제1조 ① ② 가. 제2조");
    // Bullets and unnumbered levels add nothing to the levels below.
    let bullets = list(&[lvl(0, "bullet", "*"), lvl(1, "none", "x%1y%2)"), three()]);
    check("1:0 1:1 1:2", &bullets, "* xy) ..1");
    // A symbol font's bullet, which Word gives as U+F0B7.
    check("1:0", &list(&[lvl(0, "bullet", "\u{f0b7}")]), "\u{2022}");
}

#[test]
fn levels_word_cannot_show_have_no_label_but_count() {
    check("1:0 1:1 1:0", &list(&[lvl(0, "decimal", "%1-%2"), two()]), "_ .1 _");
    check("1:0 1:1 1:2 1:2", &list(&[one(), three()]), "1 _ 1.0.1 1.0.2");
    check("1:0 1:9 1:0", &[decimals(), num(1, 0, "")].concat(), "1 _ 2");
    // A single-level list has only its first level.
    let single = list(&[lvl(0, "decimal", "%1.")]).replace("multilevel", "singleLevel");
    check("1:0 1:1 1:0", &single, "1. 2. 3.");
    // Without w:start, a level counts from 0.
    check("1:0 1:0 1:1", &list(&[one(), two()]).replace(r#"<w:start w:val="1"/>"#, ""), "0 1 1.0");
}

#[test]
fn a_list_style_gives_a_list_its_levels_but_not_its_count() {
    let style = r#"<w:style w:type="numbering" w:customStyle="1" w:styleId="Clauses"><w:name w:val="Clauses"/><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr></w:style>"#;
    let linked = r#"<w:abstractNum w:abstractNumId="1"><w:multiLevelType w:val="multilevel"/><w:numStyleLink w:val="Clauses"/></w:abstractNum>"#;
    let defining = decimals().replace("<w:lvl w:ilvl=\"0\">", r#"<w:styleLink w:val="Clauses"/><w:lvl w:ilvl="0">"#);
    let numbering =
        |defining: &str| [defining, linked, &num(1, 0, ""), &num(2, 1, ""), &num(3, 1, &start(0, 1))].concat();
    assert_eq!(
        labels(&sequence("1:0 1:0 2:0 2:1 1:0 3:0"), &numbering(&defining), style),
        ["1", "2", "1", "1.1", "3", "1"]
    );
    // No list says it defines the style.
    assert_eq!(labels(&sequence("1:0 2:0"), &numbering(&decimals()), style), ["1", ""]);
}

fn style(id: &str, based_on: &str, properties: &str) -> String {
    format!(
        r#"<w:style w:type="paragraph" w:customStyle="1" w:styleId="{id}"><w:name w:val="{id}"/><w:basedOn w:val="{based_on}"/><w:pPr>{properties}</w:pPr></w:style>"#
    )
}

/// A paragraph in a style, with other properties.
fn in_style(id: &str, properties: &str) -> String {
    format!(r#"<w:p><w:pPr><w:pStyle w:val="{id}"/>{properties}</w:pPr>{}</w:p>"#, run(id))
}

const JUST_LIST_1: &str = r#"<w:numPr><w:numId w:val="1"/></w:numPr>"#;
const NO_LIST: &str = r#"<w:numPr><w:numId w:val="0"/></w:numPr>"#;

#[test]
fn a_style_numbers_its_paragraphs_and_they_may_say_otherwise() {
    let level = |l: u8| format!(r#"<w:numPr><w:ilvl w:val="{l}"/></w:numPr>"#);
    let styles = [
        style("One", "Normal", JUST_LIST_1),
        style("Two", "Normal", &num_pr(1, 1)),
        // Its list and level are those of the style it is based on.
        style("Kid", "Two", ""),
        // Its level alone is its own.
        style("Three", "Two", &level(2)),
        style("Off", "Two", NO_LIST),
    ]
    .concat();
    let cases = [
        (in_style("One", ""), "1"),
        (in_style("Two", ""), "1.1"),
        (in_style("Kid", ""), "1.2"),
        (in_style("Three", ""), "1.2.1"),
        (in_style("Off", ""), ""),
        (in_style("Two", NO_LIST), ""),
        (in_style("Two", &level(2)), "1.2.2"),
        (in_style("Two", &level(0)), "2"),
        (in_style("Two", JUST_LIST_1), "2.1"),
        (in_style("Normal", JUST_LIST_1), "3"),
        // A level without a list is nothing.
        (in_style("Normal", &level(1)), ""),
        // Naming a list where the style names none, the level is still the
        // style's.
        (in_style("Off", JUST_LIST_1), "3.1"),
    ];
    let body: String = cases.iter().map(|(xml, _)| xml.as_str()).collect();
    let expected: Vec<&str> = cases.iter().map(|(_, label)| *label).collect();
    assert_eq!(labels(&body, &[decimals(), num(1, 0, "")].concat(), &styles), expected);
}

#[test]
fn one_style_numbers_at_each_level_of_a_list() {
    let linked = |style: &str| list(&[with(&one(), 1, &format!(r#"<w:pStyle w:val="{style}"/>"#)), two()]);
    let (u, v) = (style("U", "Normal", &num_pr(1, 0)), style("V", "Normal", &num_pr(1, 0)));
    let body = [in_style("U", ""), in_style("V", ""), in_style("U", ""), in_style("V", "")].concat();
    let both = [u, v.clone()].concat();
    // The one the level names, or the first in the styles part.
    assert_eq!(labels(&body, &linked("U"), &both), ["1", "", "2", ""]);
    assert_eq!(labels(&body, &linked("V"), &both), ["", "1", "", "2"]);
    assert_eq!(labels(&body, &linked("Gone"), &both), ["1", "", "2", ""]);
    // Named by a level, but with no numbering of its own.
    let unnumbered = [style("U", "Normal", ""), v].concat();
    assert_eq!(labels(&body, &linked("U"), &unnumbered), ["", "1", "", "2"]);
    // A paragraph naming the list itself is numbered whatever its style.
    let direct = [in_style("U", ""), in_style("V", JUST_LIST_1)].concat();
    assert_eq!(labels(&direct, &linked("U"), &both), ["1", "2"]);
}

#[test]
fn a_style_based_on_itself_ends() {
    // Word numbers only B here; docdif has only to end.
    let styles = [style("A", "B", ""), style("B", "A", &num_pr(1, 0))].concat();
    let body = [in_style("A", ""), in_style("B", "")].concat();
    assert_eq!(labels(&body, &[decimals(), num(1, 0, "")].concat(), &styles).len(), 2);
}

fn cell(properties: &str, xml: &str) -> String {
    format!(r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/>{properties}</w:tcPr>{xml}</w:tc>"#)
}

fn rows(rows: &[[String; 2]]) -> String {
    let rows: String = rows.iter().map(|r| ["<w:tr>", &r.concat(), "</w:tr>"].concat()).collect();
    format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>{rows}</w:tbl>"#
    )
}

/// A paragraph of list 1's first level.
fn item(text: &str) -> String {
    numbered(1, 0, text)
}

#[test]
fn empty_paragraphs_and_table_cells_count_in_reading_order() {
    let numbering = [decimals(), num(1, 0, "")].concat();
    assert_eq!(labels(&[item("a"), item(""), item("b")].concat(), &numbering, ""), ["1", "2", "3"]);
    let (top, under) = (r#"<w:vMerge w:val="restart"/>"#, "<w:vMerge/>");
    let body = [
        item("a"),
        rows(&[
            [cell(top, &item("t1")), cell("", &item("t2"))],
            // Merged into the cell above: counted with text, not without.
            [cell(under, &item("hidden")), cell("", &item("t4"))],
            [cell(under, &item("")), cell("", &item("t5"))],
        ]),
        item("b"),
    ]
    .concat();
    assert_eq!(labels(&body, &numbering, ""), ["1", "2", "3", "4", "5", "", "6", "7"]);
}

#[test]
fn hidden_paragraphs_and_lone_section_breaks_do_not_count() {
    let hidden = "<w:rPr><w:vanish/></w:rPr>";
    let hide_mark = |p: &str| p.replace("</w:pPr>", &format!("{hidden}</w:pPr>"));
    let hide_text = |p: &str| p.replace("<w:r>", &format!("<w:r>{hidden}"));
    let section = |p: &str| p.replace("</w:pPr>", &format!("<w:sectPr>{PAGE}</w:sectPr></w:pPr>"));
    let numbering = [decimals(), num(1, 0, "")].concat();
    let around = |middle: &str| labels(&[item("a"), middle.to_owned(), item("b")].concat(), &numbering, "");
    assert_eq!(around(&hide_mark(&hide_text(&item("x")))), ["1", "", "2"]);
    assert_eq!(around(&hide_mark(&item(""))), ["1", "", "2"]);
    // With its mark in sight it counts.
    assert_eq!(around(&hide_text(&item("x"))), ["1", "2", "3"]);
    assert_eq!(around(&section(&item(""))), ["1", "", "2"]);
    assert_eq!(around(&section(&item("x"))), ["1", "2", "3"]);
}

#[test]
fn a_style_hides_text_as_its_own_property_does() {
    let character = |id: &str, based_on: &str, rpr: &str| {
        format!(
            r#"<w:style w:type="character" w:styleId="{id}"><w:name w:val="{id}"/><w:basedOn w:val="{based_on}"/><w:rPr>{rpr}</w:rPr></w:style>"#
        )
    };
    let hiding = |id: &str, based_on: &str, rpr: &str| {
        style(id, based_on, "").replace("</w:pPr>", &format!("</w:pPr><w:rPr>{rpr}</w:rPr>"))
    };
    let (hide, show) = ("<w:vanish/>", r#"<w:vanish w:val="0"/>"#);
    let styles = [
        hiding("Hidden", "Normal", hide),
        hiding("Kid", "Hidden", ""),
        hiding("Shown", "Hidden", show),
        character("HiddenText", "", hide),
        character("KidText", "HiddenText", ""),
    ]
    .concat();
    let numbering = [decimals(), num(1, 0, "")].concat();
    // A paragraph of a style, its run and its mark with one property more.
    let of = |id: &str, rpr: &str| {
        let p = in_style(id, &num_pr(1, 0));
        let rpr = format!("<w:rPr>{rpr}</w:rPr>");
        p.replace("</w:pPr>", &format!("{rpr}</w:pPr>")).replace("<w:r>", &format!("<w:r>{rpr}"))
    };
    let (text, kid) = (r#"<w:rStyle w:val="HiddenText"/>"#, r#"<w:rStyle w:val="KidText"/>"#);
    for (paragraph, counts) in [
        (of("Hidden", ""), false),
        (of("Kid", ""), false),
        (of("Shown", ""), true),
        (of("Hidden", show), true),
        (of("Normal", text), false),
        (of("Normal", kid), false),
        (of("Normal", &format!("{text}{show}")), true),
        // Two styles that hide it show it: the property toggles.
        (of("Hidden", text), true),
        (of("Hidden", &format!("{text}{hide}")), false),
        // A paragraph style is no character style.
        (of("Normal", r#"<w:rStyle w:val="Hidden"/>"#), true),
        // Its mark is in sight.
        (item("x").replace("<w:r>", &format!("<w:r><w:rPr>{text}</w:rPr>")), true),
    ] {
        let found = labels(&[item("a"), paragraph.clone(), item("b")].concat(), &numbering, &styles);
        let expected = if counts { ["1", "2", "3"] } else { ["1", "", "2"] };
        assert_eq!(found, expected, "{paragraph}");
    }
}

#[test]
fn an_unknown_style_is_the_default_one_and_the_defaults_number_too() {
    let numbering = [decimals(), num(1, 0, "")].concat();
    let normal = |properties: &str| {
        format!(
            r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:pPr>{properties}</w:pPr></w:style>"#
        )
    };
    // With a default style of their own.
    let found = |body: &str, styles: &str| -> Vec<String> {
        let doc = read(&RawDocument::new(body).numbering(&numbering).styles(styles), View::Accept);
        doc.paragraphs().map(|p| p.label().to_owned()).collect()
    };
    let own = r#"<w:style w:type="paragraph" w:styleId="Own"><w:name w:val="Own"/></w:style>"#;
    let body = [in_style("Normal", ""), in_style("Gone", ""), in_style("Own", ""), in_style("Normal", "")].concat();
    assert_eq!(found(&body, &[&normal(&num_pr(1, 0)), own].concat()), ["1", "2", "", "3"]);

    let defaults =
        format!("<w:docDefaults><w:pPrDefault><w:pPr>{}</w:pPr></w:pPrDefault></w:docDefaults>", num_pr(1, 0));
    let level = r#"<w:numPr><w:ilvl w:val="1"/></w:numPr>"#;
    let styles = [
        defaults.as_str(),
        &normal(""),
        &style("Off", "Normal", NO_LIST),
        &style("Deep", "Normal", level),
        // The default style has the list's level already.
        &style("Same", "Deep", &num_pr(1, 0)).replace(r#"<w:basedOn w:val="Deep"/>"#, ""),
    ]
    .concat();
    let body = [
        "<w:p/>".to_owned(),
        in_style("Gone", ""),
        in_style("Off", ""),
        in_style("Deep", ""),
        in_style("Same", ""),
        in_style("Normal", NO_LIST),
        in_style("Normal", level),
        in_style("Normal", ""),
    ]
    .concat();
    assert_eq!(found(&body, &styles), ["1", "2", "", "2.1", "", "", "2.2", "3"]);
}

#[test]
fn a_list_may_restart_in_each_section() {
    let restarting = decimals().replace("<w:abstractNum ", r#"<w:abstractNum xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml" w15:restartNumberingAfterBreak="1" "#);
    let end = format!("<w:p><w:pPr><w:sectPr>{PAGE}</w:sectPr></w:pPr></w:p>");
    let body = [sequence("1:0 1:0"), end.clone(), sequence("1:0 1:1"), end, sequence("1:1")].concat();
    assert_eq!(labels(&body, &[restarting, num(1, 0, "")].concat(), ""), ["1", "2", "", "1", "1.1", "", "1.1"]);
}

#[test]
fn every_kind_of_story_counts_apart() {
    let ending = |p: String, xml: &str| p.replace("</w:p>", &format!("{xml}</w:p>"));
    let boxed = |text: &str, inner: &str| {
        let anchor = docdif_fixtures::text_box_run("BOX").replace(&paragraph("BOX"), &item(inner));
        ending(item(text), &anchor)
    };
    let noted = |text: &str, id: u32| ending(item(text), &format!(r#"<w:r><w:footnoteReference w:id="{id}"/></w:r>"#));
    let note = |id: u32, xml: &str| format!(r#"<w:footnote w:id="{id}">{xml}</w:footnote>"#);
    let body =
        [noted("a", 3), boxed("b", "x1"), rows(&[[cell("", &boxed("t", "x2")), cell("", &item("t2"))]]), noted("c", 2)]
            .concat();
    let doc = RawDocument::new(&body)
        .numbering(&[decimals(), num(1, 0, "")].concat())
        // In the part's order, which is not the references'.
        .footnotes(&[note(2, &[item("n2"), item("n2b")].concat()), note(3, &item("n3"))].concat())
        .header(HeaderType::Default, &item("default header"))
        .header(HeaderType::First, &item("first header"))
        .header(HeaderType::Even, &item("even header"))
        .footer(HeaderType::Default, &item("default footer"))
        .footer(HeaderType::First, &item("first footer"))
        .footer(HeaderType::Even, &item("even footer"));
    let doc = read(&doc, View::Accept);
    assert_eq!(
        labelled(&doc.body),
        pairs(&[("a", "1"), ("b", "2"), ("x1", "1"), ("t", "3"), ("x2", "2"), ("t2", "4"), ("c", "5")])
    );
    let notes: Vec<_> = doc.footnotes.iter().flat_map(|n| labelled(&n.blocks)).collect();
    assert_eq!(notes, pairs(&[("n2", "2"), ("n2b", "3"), ("n3", "1")]));
    let mut around: Vec<_> = doc.headers.iter().chain(&doc.footers).flat_map(|s| labelled(&s.blocks)).collect();
    around.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!(
        around,
        pairs(&[
            ("even header", "1"),
            ("default header", "2"),
            ("even footer", "3"),
            ("default footer", "4"),
            ("first header", "5"),
            ("first footer", "6"),
        ])
    );
}

#[test]
fn each_view_counts_what_it_holds() {
    let tracked = |kind: &str, element: &str, text: &str| {
        format!(
            r"<w:p><w:pPr>{}<w:rPr><w:{kind} {BY}/></w:rPr></w:pPr><w:{kind} {BY}><w:r><{element}>{text}</{element}></w:r></w:{kind}></w:p>",
            num_pr(1, 0)
        )
    };
    // A paragraph whose properties were `old`.
    let was = |now: &str, old: &str, text: &str| {
        format!("<w:p><w:pPr>{now}<w:pPrChange {BY}><w:pPr>{old}</w:pPr></w:pPrChange></w:pPr>{}</w:p>", run(text))
    };
    let body = [
        item("a"),
        tracked("del", "w:delText", "gone"),
        tracked("ins", "w:t", "new"),
        was(&num_pr(1, 0), &num_pr(1, 1), "up"),
        was(&num_pr(1, 0), "", "on"),
        was("", &num_pr(1, 0), "off"),
        item("z"),
    ]
    .concat();
    let doc = RawDocument::new(&body).numbering(&[decimals(), num(1, 0, "")].concat());
    assert_eq!(
        labelled(&read(&doc, View::Accept).body),
        pairs(&[("a", "1"), ("new", "2"), ("up", "3"), ("on", "4"), ("off", ""), ("z", "5")])
    );
    assert_eq!(
        labelled(&read(&doc, View::Reject).body),
        pairs(&[("a", "1"), ("gone", "2"), ("up", "2.1"), ("on", ""), ("off", "3"), ("z", "4")])
    );
}

#[test]
fn a_paragraph_carries_its_level_format_and_start() {
    let doc = read(&agreement(), View::Accept);
    let find = |text: &str| -> &Paragraph {
        all_paragraphs(&doc.body).into_iter().find(|p| p.text.starts_with(text)).unwrap()
    };
    let fees = find("Fees").numbering.as_deref().unwrap();
    assert_eq!((fees.num, fees.level, fees.label.as_str(), fees.start), (1, 0, "제2조", None));
    let pays = find("The library pays").numbering.as_deref().unwrap();
    assert_eq!(pays.start, Some(Start { at: 1, list: false }));
    assert_eq!(pays.describe(), r#"2.1 (level 2, "%1.%2" decimal, decimal)"#);
    assert_eq!(find("Scope").title(), "제1조 Scope");
    assert_eq!(doc.tables().next().unwrap().labels().unwrap(), [["가.", ""], ["나.", ""]]);
    assert!(doc.warnings("x").is_empty());
}

#[test]
fn what_docdif_cannot_label_is_named_in_a_warning() {
    // Word writes Hebrew letters, and "1." for a list that is not there.
    let numbering = list(&[lvl(0, "hebrew1", "%1."), lvl(1, "decimal", "%2")]);
    let doc = read(&RawDocument::new(&sequence("1:0 1:0 1:1 7:0")).numbering(&numbering), View::Accept);
    let labels: Vec<&str> = doc.paragraphs().map(Paragraph::label).collect();
    assert_eq!(labels, ["", "", "1", ""]);
    let warnings = doc.warnings("x.docx");
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].code, "numbering_unknown");
    assert_eq!(
        warnings[0].message,
        "x.docx: numbered paragraphs shown without their label: number format hebrew1 (2), undefined list (1)"
    );
}

#[test]
fn work_on_hostile_lists_is_bounded() {
    // Every label close to a thousand letters, on many paragraphs.
    let text = escape(&"%1".repeat(31));
    let numbering = list(&[with(&lvl(0, "upperRoman", &text), 28_888, "")]);
    let styles = format!(
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:pPr>{}</w:pPr></w:style>"#,
        num_pr(1, 0)
    );
    let doc = RawDocument::new(&"<w:p/>".repeat(120_000)).numbering(&numbering).styles(&styles);
    let error = read_bytes(doc.to_bytes(), View::Accept).unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidArchive);
    assert!(error.message.contains("list labels"), "{}", error.message);
    // Text Word cuts, a level there is none of, and a start beyond
    // counting, which docdif leaves out.
    let odd = [
        abstract_num(0, &[lvl(0, "decimal", &"x".repeat(100_000)), lvl(200, "decimal", "%1")]),
        num(1, 0, &start(0, i64::MAX)),
    ]
    .concat();
    assert_eq!(labels(&sequence("1:0 1:200"), &odd, ""), ["x".repeat(31), String::new()]);
}

#[test]
fn long_names_are_not_copied_for_each_paragraph() {
    // A number format's name is kept short, though each %1 and each w:num
    // repeats it.
    let name = "x".repeat(300_000);
    let numbering = list(&[lvl(0, &name, &"%1".repeat(31))]);
    let doc = read(&RawDocument::new(&sequence(&"1:0 ".repeat(50))).numbering(&numbering), View::Accept);
    assert!(doc.paragraphs().all(|p| p.numbering.as_ref().unwrap().format.len() < 1500));
    let formats: Vec<_> = doc.paragraphs().map(|p| &p.numbering.as_ref().unwrap().format).collect();
    assert!(formats.iter().all(|f| std::sync::Arc::ptr_eq(f, formats[0])));
    let warnings = doc.warnings("x.docx");
    assert!(warnings[0].message.len() < 200, "{}", warnings[0].message);
    // A w:numId is a number: a long text, which every paragraph of a style
    // would hold, is none.
    let styles =
        style("Long", "Normal", &num_pr(1, 0)).replace(r#"w:numId w:val="1""#, &format!(r#"w:numId w:val="{name}""#));
    let numbering = [decimals(), num(1, 0, "")].concat().replace(r#"w:numId="1""#, &format!(r#"w:numId="{name}""#));
    assert_eq!(labels(&in_style("Long", ""), &numbering, &styles), [""]);
}

#[test]
fn an_abstract_list_is_named_by_number() {
    // As in Word, which numbers on either way.
    let level = lvl(0, "decimal", "%1.");
    let padded = num(1, 1, "").replace(r#"abstractNumId w:val="1""#, r#"abstractNumId w:val="01""#);
    for numbering in [
        [abstract_num(1, std::slice::from_ref(&level)), padded].concat(),
        [abstract_num(1, &[level]).replace(r#"abstractNumId="1""#, r#"abstractNumId="01""#), num(1, 1, "")].concat(),
    ] {
        assert!(numbering.contains("\"01\""));
        assert_eq!(labels(&sequence("1:0 1:0"), &numbering, ""), ["1.", "2."]);
    }
}

#[test]
fn a_symbol_is_not_the_text_of_its_code() {
    let format = |text: &str| {
        let doc = read(&RawDocument::new(&sequence("1:0")).numbering(&list(&[lvl(0, "bullet", text)])), View::Accept);
        doc.paragraphs().next().unwrap().numbering.clone().unwrap()
    };
    let (symbol, text) = (format("\u{F0B7}"), format("U+F0B7"));
    assert!(symbol.differs(&text));
    assert_eq!(
        symbol.describe(),
        r#"\u{2022} (level 1, "U+F0B7" bullet, starts the list at 1)"#.replace("\\u{2022}", "\u{2022}")
    );
}

#[test]
fn a_list_not_defined_is_described_at_any_level() {
    // Word shows "1." there at level 256 as at the first.
    let doc = read(&RawDocument::new(&sequence("9:255")), View::Accept);
    let numbering = doc.paragraphs().next().unwrap().numbering.clone().unwrap();
    assert_eq!(numbering.describe(), "no label (level 256, undefined list)");
    assert!(doc.warnings("x.docx")[0].message.contains("undefined list"));
}

#[test]
fn a_document_can_be_shared_between_threads() {
    fn shared<T: Send + Sync>() {}
    shared::<Document>();
}
