//! Resolving a message: plural forms, numbers, arguments, isolation and `en-XA`.

mod common;

use common::*;
use luna_i18n::{Args, args, msg, text};

const EN: &str = r#"
[hud.keys]
one = "You found {count} key."
other = "You found {count} keys."
description = "Shown when the player picks up keys; count is how many they hold now."
"#;

const ZH: &str = r#"
[hud.keys]
other = "你找到了 {count} 把钥匙。"
source = "fccfa08c64f60f96"
"#;

fn keys(test: &str) -> luna_app::App {
    app_with(
        test,
        &[
            ("strings/en.strings.toml", EN),
            ("strings/zh-CN.strings.toml", ZH),
        ],
    )
}

#[test]
fn english_plural_forms_follow_cldr_one_for_1_other_for_2_and_1_point_0() {
    let app = keys("plural-en");
    let w = &app.registry;
    assert_eq!(text(w, "hud.keys", args! { count: 1 }), "You found 1 key.");
    assert_eq!(text(w, "hud.keys", args! { count: 2 }), "You found 2 keys.");
    assert_eq!(text(w, "hud.keys", args! { count: 0 }), "You found 0 keys.");
    assert_eq!(
        text(w, "hud.keys", args! { count: "1.0" }),
        "You found 1.0 keys."
    );
    assert_eq!(
        text(w, "hud.keys", args! { count: 1.5 }),
        "You found 1.5 keys."
    );
}

#[test]
fn chinese_uses_other_for_every_count() {
    let mut app = keys("plural-zh");
    switch(&mut app, "zh-CN");
    for (count, want) in [(1, "你找到了 1 把钥匙。"), (2, "你找到了 2 把钥匙。")] {
        assert_eq!(
            text(&app.registry, "hud.keys", args! { count: count }),
            want
        );
    }
}

#[test]
fn a_missing_or_non_numeric_count_uses_other_and_logs_once() {
    let app = keys("no-count");
    start_log();
    for _ in 0..2 {
        assert_eq!(
            text(&app.registry, "hud.keys", args! { count: "many" }),
            "You found many keys."
        );
        assert_eq!(
            text(&app.registry, "hud.keys", Args::default()),
            "You found {count} keys."
        );
    }
    assert_eq!(
        logged(),
        [
            "luna.i18n: hud.keys: count \"many\" is no number; showing the form other",
            "luna.i18n: hud.keys: no argument count",
        ]
    );
}

const NUMBERS: [(&str, &str); 3] = [
    ("strings/en.strings.toml", "[n]\ntext = \"{n}\"\n"),
    (
        "strings/de.strings.toml",
        "[n]\ntext = \"{n}\"\nsource = \"0\"\n",
    ),
    (
        "strings/zh-CN.strings.toml",
        "[n]\ntext = \"{n}\"\nsource = \"0\"\n",
    ),
];

/// `n` written as `language` writes it.
fn number(app: &mut luna_app::App, language: &str, n: luna_i18n::Arg) -> String {
    switch(app, language);
    text(&app.registry, "n", args! { n: n })
}

#[test]
fn integers_are_grouped_for_the_language() {
    let mut app = app_with("integers", &NUMBERS);
    let n = || luna_i18n::Arg::Int(12345);
    assert_eq!(number(&mut app, "en", n()), "12,345");
    assert_eq!(number(&mut app, "zh-CN", n()), "12,345");
    assert_eq!(number(&mut app, "de", n()), "12.345");
    assert_eq!(number(&mut app, "en", luna_i18n::Arg::Int(-7)), "-7");
}

#[test]
fn floats_use_their_shortest_round_trip_digits() {
    let mut app = app_with("floats", &NUMBERS);
    let n = luna_i18n::Arg::Number;
    assert_eq!(number(&mut app, "en", n(0.1 + 0.2)), "0.30000000000000004");
    assert_eq!(number(&mut app, "en", n(1.5)), "1.5");
    assert_eq!(number(&mut app, "en", n(1.0)), "1");
    assert_eq!(number(&mut app, "en", n(12345.25)), "12,345.25");
    assert_eq!(number(&mut app, "de", n(12345.25)), "12.345,25");
}

#[test]
fn non_finite_numbers_are_written_as_javascript_writes_them() {
    let mut app = app_with("non-finite", &NUMBERS);
    let n = luna_i18n::Arg::Number;
    assert_eq!(number(&mut app, "en", n(f64::NAN)), "NaN");
    assert_eq!(number(&mut app, "en", n(f64::INFINITY)), "Infinity");
    assert_eq!(number(&mut app, "de", n(f64::NEG_INFINITY)), "-Infinity");
}

#[test]
fn double_braces_are_literal_braces() {
    let en = "[braces]\ntext = \"{{name}} is {name}, }} closes\"\n";
    let app = app_with("braces", &[("strings/en.strings.toml", en)]);
    assert_eq!(
        text(&app.registry, "braces", args! { name: "Ada" }),
        "{name} is Ada, } closes"
    );
}

#[test]
fn a_missing_argument_leaves_its_placeholder_and_logs_once() {
    let en = "[greet]\ntext = \"Hello {name}, {title}\"\n";
    let app = app_with("missing-arg", &[("strings/en.strings.toml", en)]);
    start_log();
    for _ in 0..2 {
        assert_eq!(
            text(
                &app.registry,
                "greet",
                args! { title: "captain", unused: 3 }
            ),
            "Hello {name}, captain"
        );
    }
    assert_eq!(logged(), ["luna.i18n: greet: no argument name"]);
}

#[test]
fn a_message_argument_resolves_in_the_same_language() {
    let en = r#"
[demo.layout.settings]
text = "{title} settings"

[demo.layout.physics]
text = "Physics"

[demo.layout.audio]
text = "Audio"
"#;
    let zh = r#"
[demo.layout.settings]
text = "{title}设置"
source = "17daee23de349f3a"

[demo.layout.physics]
text = "物理"
source = "e753b5a329756301"
"#;
    let files = [
        ("strings/en.strings.toml", en),
        ("strings/zh-CN.strings.toml", zh),
    ];
    let mut app = app_with("message-arg", &files);
    let settings = |app: &luna_app::App, title: &str| {
        luna_i18n::resolve(
            &app.registry,
            &msg("demo.layout.settings")
                .with(args! { title: msg(title) })
                .into(),
        )
    };
    assert_eq!(settings(&app, "demo.layout.physics"), "Physics settings");
    switch(&mut app, "zh-CN");
    assert_eq!(settings(&app, "demo.layout.physics"), "物理设置");
    assert_eq!(settings(&app, "demo.layout.audio"), "Audio设置");
}

#[test]
fn right_to_left_text_in_a_left_to_right_message_is_isolated_and_chinese_is_not() {
    let en = "[joined]\ntext = \"{name} joined with {n} keys\"\n";
    let ar = "[joined]\ntext = \"انضم {name} مع {n} مفاتيح\"\nsource = \"0\"\n";
    let files = [
        ("strings/en.strings.toml", en),
        ("strings/ar.strings.toml", ar),
    ];
    let mut app = app_with("isolate", &files);
    let joined =
        |app: &luna_app::App, name: &str| text(&app.registry, "joined", args! { name: name, n: 3 });
    assert_eq!(
        joined(&app, "שלום"),
        "\u{2067}שלום\u{2069} joined with 3 keys"
    );
    assert_eq!(joined(&app, "小明"), "小明 joined with 3 keys");
    assert_eq!(joined(&app, "42"), "42 joined with 3 keys");
    switch(&mut app, "ar");
    assert!(luna_i18n::is_rtl("ar"));
    assert_eq!(joined(&app, "Bob"), "انضم \u{2066}Bob\u{2069} مع 3 مفاتيح");
    assert_eq!(joined(&app, "مريم"), "انضم مريم مع 3 مفاتيح");
}

#[test]
fn a_placeholder_inside_a_bbcode_tag_is_refused_with_its_position() {
    let en = "[tinted]\ntext = \"[color={c}]hi[/color]\"\n\n[bold]\ntext = \"[b]{name}[/b]\"\n";
    start_log();
    let app = app_with("tag", &[("strings/en.strings.toml", en)]);
    assert_eq!(
        logged(),
        [
            "luna.i18n: strings/en.strings.toml:2:16: {c} is inside the tag [color={c}]; an \
          argument is text, never markup"
        ]
    );
    assert_eq!(text(&app.registry, "tinted", Args::default()), "tinted");
    assert_eq!(
        text(&app.registry, "bold", args! { name: "Ada" }),
        "[b]Ada[/b]"
    );
}

#[test]
fn en_xa_accents_lengthens_and_brackets_keeping_placeholders_and_tags() {
    let en = r#"
[start]
text = "Start"

[cancel]
text = "Cancel"

[percent]
text = "{value}%"

[settings]
text = "{title} settings"

[drop]
one = "Drop {count} more sphere into the scene?"
other = "Drop {count} more spheres into the scene?"

[rich]
text = "[b]luna[/b] draws its own [color=#7fd4ff]rich text[/color]"
"#;
    let mut app = app_with("en-xa", &[("strings/en.strings.toml", en)]);
    switch(&mut app, "en-XA");
    assert_eq!(luna_i18n::language(&app.registry), "en-XA");
    let w = &app.registry;
    assert_eq!(text(w, "start", Args::default()), "«Šţàŕţ~~»");
    assert_eq!(text(w, "cancel", Args::default()), "«Çàñçéļ~~~»");
    assert_eq!(text(w, "percent", args! { value: 40 }), "«40%~»");
    assert_eq!(
        text(w, "settings", args! { title: "T" }),
        "«T šéţţíñĝš~~~~»"
    );
    assert_eq!(
        text(w, "drop", args! { count: 3 }),
        "«Ďŕöp 3 möŕé špĥéŕéš íñţö ţĥé šçéñé?~~~~~~~~~~~~~~»"
    );
    assert_eq!(
        text(w, "rich", Args::default()),
        "«[b]ļüñà[/b] ďŕàŵš íţš öŵñ [color=#7fd4ff]ŕíçĥ ţéxţ[/color]~~~~~~~~~~~~»"
    );
}

#[test]
fn arguments_read_and_write_as_json_objects() {
    let a = args! { count: 3, name: "Ann", share: 0.5, title: msg("demo.layout.physics") };
    let json = serde_json::json!({
        "count": 3, "name": "Ann", "share": 0.5, "title": { "key": "demo.layout.physics" }
    });
    assert_eq!(a.to_json(), json);
    assert_eq!(Args::from_json(&json), a);
    let whole = serde_json::json!({ "big": 9007199254740993u64, "n": 2.0, "odd": [1] });
    assert_eq!(
        Args::from_json(&whole),
        args! { big: 9007199254740992.0, n: 2 },
        "an integral number below 2^53 is an integer, another a number; other values are no argument"
    );
}

#[test]
fn a_language_names_the_characters_it_draws_beside_its_tables_text() {
    let of = luna_i18n::drawn_characters;
    let has = |language: &str, all: &str| all.chars().all(|c| of(language).contains(c));
    assert!(has("en", "0123456789-,."), "{:?}", of("en"));
    assert!(of("en").is_ascii(), "{:?}", of("en"));
    // French groups with a narrow no-break space, Swedish writes a minus sign, Persian its own
    // digits and separators.
    assert!(has("fr", "0123456789\u{202f},"), "{:?}", of("fr"));
    assert!(has("sv", "\u{2212}"), "{:?}", of("sv"));
    assert!(has("fa", "۰۱۲۳۴۵۶۷۸۹٫٬"), "{:?}", of("fa"));
    // The pseudo-locale writes English numbers and every letter it accents, in its brackets.
    assert!(has("en-XA", "0123456789-,.àžÀŽ«»~"), "{:?}", of("en-XA"));
}
