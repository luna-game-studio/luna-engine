//! `check_strings`: what every module with tables runs on its `strings/`.

mod common;

use std::path::PathBuf;

use common::*;
use luna_i18n::testing::{Behind, LanguageReport, StringsReport, check_strings};

const EN: &str = r#"# The test's English.
[demo.layout.row]
text = "Row {index} of a long list that scrolls"
description = "One of the rows of the scroll container."

[demo.dialog.drop_spheres]
one = "Drop {count} more sphere into the scene?"
other = "Drop {count} more spheres into the scene?"
description = "The confirmation dialog's question."

[demo.label.rich]
text = "[b]luna[/b] draws [color=#7fd4ff]rich text[/color]"
"#;

const ROW: &str = "25648794f4217125";
const DROP: &str = "90c472418f4eb77c";

/// A directory holding the English table and `zh-Hans`'s `zh`.
fn tables(test: &str, zh: &str) -> PathBuf {
    let root = project(&format!("check-{test}"), &[]);
    let dir = root.join("strings");
    write(
        &dir,
        &[("en.strings.toml", EN), ("zh-Hans.strings.toml", zh)],
    );
    dir
}

fn zh_file(dir: &std::path::Path) -> String {
    dir.join("zh-Hans.strings.toml").display().to_string()
}

#[test]
fn check_strings_fails_on_placeholders_that_differ_from_english_with_their_position() {
    let rich =
        luna_data::toml::parse("text = \"[b]luna[/b] draws [color=#7fd4ff]rich text[/color]\"")
            .unwrap()
            .hash64();
    let zh = format!(
        r#"[demo.layout.row]
text = "可滚动长列表的第 {{i}} 行"
source = "{ROW}"

[demo.dialog.drop_spheres]
other = "再往场景里投放 {{count}} 个球体？"
source = "{DROP}"

[demo.label.rich]
text = "[b]luna[/b] 自己绘制富文本"
source = "{rich:016x}"
"#
    );
    let dir = tables("placeholders", &zh);
    let file = zh_file(&dir);
    assert_eq!(
        check_strings(&dir, "demo.").unwrap_err(),
        [
            format!("{file}:1:1: demo.layout.row lacks {{index}}, which English has"),
            format!("{file}:1:1: demo.layout.row has {{i}}, which English lacks"),
            format!("{file}:9:1: demo.label.rich lacks [/color], which English has"),
            format!("{file}:9:1: demo.label.rich lacks [color=#7fd4ff], which English has"),
        ]
    );

    // A stale translation was made from other English: it is reported, not compared.
    let stale = "[demo.layout.row]\ntext = \"第 {i} 行\"\nsource = \"0000000000000000\"\n";
    let dir = tables("placeholders-stale", stale);
    assert!(check_strings(&dir, "demo.").is_ok());
}

#[test]
fn check_strings_fails_on_a_category_the_language_never_selects() {
    let zh = format!(
        "[demo.dialog.drop_spheres]\none = \"投放 {{count}} 个球体？\"\nother = \"投放 {{count}} 个球体？\"\nsource = \"{DROP}\"\n"
    );
    let dir = tables("category", &zh);
    let file = zh_file(&dir);
    assert_eq!(
        check_strings(&dir, "demo.").unwrap_err(),
        [format!(
            "{file}:1:1: demo.dialog.drop_spheres: zh-Hans selects only other; remove one"
        )]
    );
}

#[test]
fn check_strings_fails_on_a_plural_message_without_other() {
    let root = project("check-other", &[]);
    let dir = root.join("strings");
    let en = "[hud.keys]\none = \"You found {count} key.\"\n";
    write(&dir, &[("en.strings.toml", en)]);
    let file = dir.join("en.strings.toml").display().to_string();
    assert_eq!(
        check_strings(&dir, "").unwrap_err(),
        [format!(
            "{file}:1:1: hud.keys: a plural message needs other, the form for every other count"
        )]
    );
}

#[test]
fn check_strings_fails_on_a_translation_without_source_naming_the_hash() {
    let zh = "[demo.dialog.drop_spheres]\nother = \"再往场景里投放 {count} 个球体？\"\n";
    let dir = tables("no-source", zh);
    let file = zh_file(&dir);
    assert_eq!(
        check_strings(&dir, "demo.").unwrap_err(),
        [format!(
            "{file}:1:1: demo.dialog.drop_spheres: source is missing; the English hashes to \"{DROP}\""
        )]
    );
}

#[test]
fn check_strings_fails_on_description_in_a_translation() {
    let zh = format!(
        "[demo.layout.row]\ntext = \"可滚动长列表的第 {{index}} 行\"\ndescription = \"行\"\nsource = \"{ROW}\"\n"
    );
    let dir = tables("description", &zh);
    let file = zh_file(&dir);
    assert_eq!(
        check_strings(&dir, "demo.").unwrap_err(),
        [format!(
            "{file}:1:1: demo.layout.row: description is English's; remove it from the translation"
        )]
    );
}

#[test]
fn check_strings_fails_on_a_reserved_word_as_an_id_part() {
    let root = project("check-reserved", &[]);
    let dir = root.join("strings");
    let en = "[menu.start]\ntext = \"Start\"\n\n[menu.source.code]\ntext = \"Source code\"\n";
    write(&dir, &[("en.strings.toml", en)]);
    let file = dir.join("en.strings.toml").display().to_string();
    assert_eq!(
        check_strings(&dir, "").unwrap_err(),
        [format!(
            "{file}:4:7: source is never an id part: text, zero, one, two, few, many, other, \
             description and source are a message's keys"
        )]
    );
}

#[test]
fn check_strings_fails_on_what_english_lacks_and_on_a_translation_of_another_shape() {
    let zh = format!(
        "[demo.layout.rows]\ntext = \"行\"\nsource = \"{ROW}\"\n\n[demo.dialog.drop_spheres]\ntext = \"投放\"\nsource = \"{DROP}\"\n"
    );
    let dir = tables("shape", &zh);
    write(&dir, &[("zh_TW.strings.toml", "")]);
    let file = zh_file(&dir);
    let posix = dir.join("zh_TW.strings.toml").display().to_string();
    assert_eq!(
        check_strings(&dir, "demo.").unwrap_err(),
        [
            format!("{file}:1:1: English has no demo.layout.rows; nearest: demo.layout.row"),
            format!(
                "{file}:5:1: demo.dialog.drop_spheres: English has the plural forms one, \
                 other; write the forms zh-Hans selects: other"
            ),
            format!("{posix}: write the language as a BCP 47 tag: zh-TW"),
        ]
    );
}

#[test]
fn check_strings_reports_missing_and_stale_without_failing() {
    let zh = format!(
        "[demo.layout.row]\ntext = \"可滚动长列表的第 {{index}} 行\"\nsource = \"{ROW}\"\n\n\
         [demo.dialog.drop_spheres]\nother = \"投放 {{count}} 个球体？\"\nsource = \"0123456789abcdef\"\n"
    );
    let dir = tables("report", &zh);
    let rich =
        luna_data::toml::parse("text = \"[b]luna[/b] draws [color=#7fd4ff]rich text[/color]\"")
            .unwrap()
            .hash64();
    assert_eq!(
        check_strings(&dir, "demo.").unwrap(),
        StringsReport {
            languages: vec![LanguageReport {
                module: "demo".into(),
                language: "zh-Hans".into(),
                missing: vec![Behind {
                    id: "demo.label.rich".into(),
                    source: format!("{rich:016x}"),
                }],
                stale: vec![Behind {
                    id: "demo.dialog.drop_spheres".into(),
                    source: DROP.into(),
                }],
            }],
        }
    );
}
