//! The code highlighter (Godot's CodeHighlighter): keywords, members, functions, numbers,
//! symbols and colour regions by worked example, and a text edit coloured from its rules blob.

use luna_ui::testing::UiTestApp;
use luna_ui::widgets::highlighter::*;
use luna_ui::widgets::text_edit::*;

const FONT: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const KEY: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const NUM: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
const SYM: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const FUN: [f32; 4] = [1.0, 1.0, 0.0, 1.0];
const MEM: [f32; 4] = [0.0, 1.0, 1.0, 1.0];
const STR: [f32; 4] = [1.0, 0.0, 1.0, 1.0];
const COM: [f32; 4] = [0.5, 0.5, 0.5, 1.0];

fn highlighter(uint_suffix: bool) -> CodeHighlighter {
    let colors = UiCodeHighlighter {
        number_color: NUM,
        symbol_color: SYM,
        function_color: FUN,
        member_variable_color: MEM,
        uint_suffix,
    };
    let rules = "keyword 1 0 0 1 if return\n\
                 member 1 0 0 1 self\n\
                 region 1 0 1 1 \" \"\n\
                 region 0.5 0.5 0.5 1 #\n\
                 region 0.5 0.5 0.5 1 /* */\n\
                 bad line";
    CodeHighlighter::from_rules(&colors, FONT, rules)
}

fn line(h: &CodeHighlighter, text: &str) -> Vec<(usize, [f32; 4])> {
    (h.highlight(text).into_iter())
        .map(|(l, c, color)| {
            assert_eq!(l, 0);
            (c, color)
        })
        .collect()
}

#[test]
fn words_numbers_and_symbols_take_their_colours() {
    let h = highlighter(false);
    assert_eq!(
        line(&h, "if x(1)"),
        [(0, KEY), (2, SYM), (3, FUN), (4, SYM), (5, NUM), (6, SYM)]
    );
    // Members after a dot; a member keyword after a dot is a member.
    assert_eq!(line(&h, "a.b"), [(0, FONT), (1, SYM), (2, MEM)]);
    assert_eq!(line(&h, "self.self"), [(0, KEY), (4, SYM), (5, MEM)]);
    // Hex, floats and exponents stay numbers; a `u` suffix only when allowed.
    assert_eq!(line(&h, "0x1F 1.5e3"), [(0, NUM), (4, SYM), (5, NUM)]);
    assert_eq!(line(&h, "1u"), [(0, NUM), (1, FONT)]);
    assert_eq!(line(&highlighter(true), "1u"), [(0, NUM)]);
    // Words with digits are words.
    assert_eq!(line(&h, "a1"), [(0, FONT)]);
}

#[test]
fn colour_regions_run_to_their_end_key_or_the_line_end() {
    let h = highlighter(false);
    // A string with an escape coloured as a symbol.
    assert_eq!(
        line(&h, r#"x "a\"b" y"#),
        [
            (0, FONT),
            (1, SYM),
            (2, STR),
            (4, SYM),
            (6, STR),
            (8, SYM),
            (9, FONT)
        ]
    );
    assert_eq!(line(&h, "x # c"), [(0, FONT), (1, SYM), (2, COM)]);
    // A block comment goes on to the next lines until it ends.
    let text = "a /* b\nc\nd */ e";
    let colors = h.highlight(text);
    assert_eq!(
        colors,
        [
            (0, 0, FONT),
            (0, 1, SYM),
            (0, 2, COM),
            (1, 0, COM),
            (2, 0, COM),
            (2, 4, SYM),
            (2, 5, FONT),
        ]
    );
}

#[test]
fn colour_regions_need_unique_symbol_keys_longest_first() {
    let mut h = CodeHighlighter::default();
    assert!(h.add_color_region("#", "", COM, false).is_ok());
    assert!(h.add_color_region("/*", "*/", COM, false).is_ok());
    assert!(h.add_color_region("#", "x", COM, false).is_err());
    assert!(h.add_color_region("a", "", COM, false).is_err());
    assert!(h.add_color_region("'", "b", COM, false).is_err());
    let starts: Vec<&str> = h.regions().iter().map(|r| r.start.as_str()).collect();
    assert_eq!(starts, ["/*", "#"]);
    assert!(h.regions()[1].line_only);
}

#[test]
fn a_text_edit_with_a_code_highlighter_is_coloured_from_its_rules() {
    let mut ui = UiTestApp::new();
    let e = ui.spawn("text_edit", ui.root);
    ui.step();
    let colors = UiCodeHighlighter {
        number_color: NUM,
        ..UiCodeHighlighter::default()
    };
    ui.registry().insert(e, (colors,));
    let id = ui.registry().register_blob(HIGHLIGHT_RULES_BLOB);
    ui.registry()
        .set_blob(e, id, b"keyword 1 0 0 1 if".to_vec());
    text_edit(ui.registry(), e, |t| t.set_text("if 1")).unwrap();
    ui.step();
    let words = |ui: &mut UiTestApp| -> Vec<u32> {
        let w = ui.registry();
        let bytes = w.blob(e, w.blob_id(HIGHLIGHTS_BLOB).unwrap()).unwrap();
        (bytes.as_chunks::<4>().0.iter())
            .map(|w| u32::from_le_bytes(*w))
            .collect()
    };
    let h = words(&mut ui);
    // `if` red from column 0, then the space and `1`.
    assert_eq!(h.len(), 3 * 6);
    assert_eq!(&h[..2], [0, 0]);
    assert_eq!(f32::from_bits(h[2]), 1.0);
    assert_eq!(&h[12..14], [0, 3]);
    assert_eq!(f32::from_bits(h[13 + 2]), 1.0);

    // An edit colours again.
    text_edit(ui.registry(), e, |t| t.set_text("1")).unwrap();
    ui.step();
    assert_eq!(words(&mut ui).len(), 6);
}
