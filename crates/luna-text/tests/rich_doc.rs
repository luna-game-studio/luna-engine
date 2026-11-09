//! Rich-text documents: the push / pop API, the BBCode parser with its literal fallbacks,
//! paragraphs, character counts, list prefixes and the parsed text.

use luna_text::rich::{
    Align, BbcodeEnv, DefaultFont, ItemKind, ListType, ParagraphItem, RichDoc, color_from_string,
    godot_to_int,
};
use wasm_bindgen_test::wasm_bindgen_test;

fn parse(bbcode: &str) -> RichDoc {
    let mut d = RichDoc::new();
    d.append_text(bbcode, &BbcodeEnv::default());
    d
}

#[wasm_bindgen_test(unsupported = test)]
fn add_text_splits_paragraphs_at_newlines_and_keeps_carriage_returns_inside() {
    let mut d = RichDoc::new();
    d.add_text("one\r\ntwo\rstill two\nthree");
    assert_eq!(d.paragraph_count(), 3);
    assert_eq!(d.parsed_text(), "one\ntwo\rstill two\nthree");
    // Text, newline and the next text: 3 + 1 + 13 + 1 + 5.
    assert_eq!(d.total_character_count(), 23);
}

#[wasm_bindgen_test(unsupported = test)]
fn text_added_after_text_joins_the_same_item() {
    let mut d = RichDoc::new();
    d.add_text("ab");
    d.add_text("cd");
    let texts: Vec<_> = (d.items().iter())
        .filter_map(|it| match &it.kind {
            ItemKind::Text(t) => Some(t.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["abcd"]);
}

#[wasm_bindgen_test(unsupported = test)]
fn a_paragraph_starts_a_new_line_only_after_content() {
    let mut d = RichDoc::new();
    d.push_paragraph(ParagraphItem {
        alignment: Align::Center,
        ..Default::default()
    });
    assert_eq!(
        d.paragraph_count(),
        1,
        "an empty first line takes the paragraph"
    );
    d.add_text("x");
    d.pop();
    d.push_indent(1);
    assert_eq!(d.paragraph_count(), 2);
    let mut d = RichDoc::new();
    d.push_color([1.0, 0.0, 0.0, 1.0]);
    d.push_paragraph(ParagraphItem {
        alignment: Align::Right,
        ..Default::default()
    });
    assert_eq!(d.paragraph_count(), 1, "formatting alone is no content");
}

#[wasm_bindgen_test(unsupported = test)]
fn pop_on_the_document_root_is_refused_and_pushes_into_a_table_are_too() {
    let mut d = RichDoc::new();
    assert!(!d.pop());
    assert!(d.push_table(2, Default::default(), -1));
    assert!(!d.push_color([1.0; 4]), "only cells go into a table");
    d.add_text("ignored");
    assert_eq!(d.parsed_text(), "");
    assert!(d.push_cell());
    d.add_text("a");
    assert_eq!(d.current_table_column(), -1);
    assert!(d.pop());
    assert_eq!(d.current_table_column(), 1);
}

#[wasm_bindgen_test(unsupported = test)]
fn bbcode_tags_build_items_and_the_parsed_text_drops_them() {
    let d = parse("[b]bold[/b] [i]it[/i] [code]x[/code][color=red]r[/color][lb]x[rb]");
    assert_eq!(d.parsed_text(), "bold it xr[x]");
    let fonts: Vec<_> = (d.items().iter())
        .filter_map(|it| match &it.kind {
            ItemKind::Font(f) => Some(f.kind),
            _ => None,
        })
        .collect();
    assert_eq!(
        fonts,
        [DefaultFont::Bold, DefaultFont::Italics, DefaultFont::Mono]
    );
}

#[wasm_bindgen_test(unsupported = test)]
fn bold_inside_italics_is_bold_italics() {
    let d = parse("[i]a[b]b[/b][/i]");
    let last = (d.items().iter()).rev().find_map(|it| match &it.kind {
        ItemKind::Font(f) => Some(f.kind),
        _ => None,
    });
    assert_eq!(last, Some(DefaultFont::BoldItalics));
    let mut d = RichDoc::new();
    d.push_italics();
    d.push_bold();
    let last = (d.items().iter()).rev().find_map(|it| match &it.kind {
        ItemKind::Font(f) => Some(f.kind),
        _ => None,
    });
    assert_eq!(last, Some(DefaultFont::BoldItalics));
}

#[wasm_bindgen_test(unsupported = test)]
fn mismatched_closers_and_unknown_tags_stay_literal() {
    assert_eq!(parse("[b]x[/i]y[/b]").parsed_text(), "x[/i]y");
    assert_eq!(parse("a[nope]b").parsed_text(), "a[nope]b");
    assert_eq!(parse("a[/b]c").parsed_text(), "a[/b]c");
    assert_eq!(parse("open [b no end").parsed_text(), "open [b no end");
    assert_eq!(parse("[]").parsed_text(), "[]");
    // Brackets inside quotes do not close a tag.
    assert_eq!(parse("[url=\"a]b\"]t[/url]").parsed_text(), "t");
}

#[wasm_bindgen_test(unsupported = test)]
fn character_tags_insert_their_characters() {
    assert_eq!(parse("[char=41][char=0x42]").parsed_text(), "AB");
    assert_eq!(
        parse("[zwj][shy][lrm]").parsed_text(),
        "\u{200d}\u{ad}\u{200e}"
    );
    // Godot's table maps `rli` to U+2027.
    assert_eq!(parse("[rli]").parsed_text(), "\u{2027}");
    assert_eq!(parse("a[br]b").parsed_text(), "a\rb");
}

#[wasm_bindgen_test(unsupported = test)]
fn lists_trim_their_first_newline_and_end_their_last_item() {
    let d = parse("[ul]\none\ntwo[/ul]after");
    // A list adds a tab to the parsed text.
    assert_eq!(d.parsed_text(), "\tone\ntwo\nafter");
    let d = parse("[ul][/ul]x");
    assert_eq!(d.parsed_text(), "\t\nx", "an empty list has one item");
}

#[wasm_bindgen_test(unsupported = test)]
fn ordered_list_types_follow_the_exact_tag_text() {
    let kinds = |s: &str| -> Vec<(ListType, bool)> {
        (parse(s).items().iter())
            .filter_map(|it| match &it.kind {
                ItemKind::List(l) => Some((l.list_type, l.capitalize)),
                _ => None,
            })
            .collect()
    };
    assert_eq!(kinds("[ol]a[/ol]"), [(ListType::Numbers, false)]);
    assert_eq!(kinds("[ol type=A]a[/ol]"), [(ListType::Letters, true)]);
    assert_eq!(kinds("[ol type=i]a[/ol]"), [(ListType::Roman, false)]);
    assert_eq!(kinds("[ul bullet=*]a[/ul]"), [(ListType::Dots, false)]);
    // Not an exact form: an unknown tag.
    assert!(kinds("[ol type=x]a[/ol]").is_empty());
}

#[wasm_bindgen_test(unsupported = test)]
fn list_prefixes_number_rows_and_compose_nested_levels() {
    let d = parse("[ol]one\ntwo\n[ol]inner[/ol][/ol]");
    let prefixes: Vec<_> = (0..d.paragraph_count()).map(|p| d.list_prefix(p)).collect();
    assert_eq!(
        prefixes,
        [
            Some("1. ".into()),
            Some("2. ".into()),
            Some("2.1. ".into()),
            None
        ]
    );
    let d = parse("[ol type=a]a\nb[/ol][ol type=I]x[/ol][ul]u[/ul]");
    assert_eq!(d.list_prefix(1).as_deref(), Some("b. "));
    assert_eq!(d.list_prefix(2).as_deref(), Some("I. "));
    assert_eq!(d.list_prefix(3).as_deref(), Some("• "));
}

#[wasm_bindgen_test(unsupported = test)]
fn letters_and_roman_numerals_count_as_godot_does() {
    use luna_text::rich::{letters, roman};
    assert_eq!(letters(1, false), "a");
    assert_eq!(letters(26, false), "z");
    assert_eq!(letters(27, true), "AA");
    assert_eq!(letters(703, false), "aaa");
    assert_eq!(roman(1994, true), "MCMXCIV");
    assert_eq!(roman(4, false), "iv");
    assert_eq!(roman(0, false), "");
    assert_eq!(roman(4000, false), "ERR");
}

#[wasm_bindgen_test(unsupported = test)]
fn integers_parse_as_godot_concatenating_digits() {
    assert_eq!(godot_to_int("connected=true"), 0);
    assert_eq!(godot_to_int("1a2b3"), 123);
    assert_eq!(godot_to_int("-12.9"), -12);
    assert_eq!(godot_to_int("4-2"), 42);
    assert_eq!(godot_to_int(""), 0);
}

#[wasm_bindgen_test(unsupported = test)]
fn colours_parse_hex_and_names_with_a_fallback() {
    let fb = [0.5; 4];
    assert_eq!(color_from_string("#ff0000", fb), [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(color_from_string("0f08", fb), [0.0, 1.0, 0.0, 8.0 / 15.0]);
    assert_eq!(color_from_string("Red", fb), [1.0, 0.0, 0.0, 1.0]);
    let blue = color_from_string("alice blue", fb);
    assert_eq!(blue, [240.0 / 255.0, 248.0 / 255.0, 1.0, 1.0]);
    assert_eq!(color_from_string("notacolour", fb), fb);
}

#[wasm_bindgen_test(unsupported = test)]
fn paragraph_options_set_alignment_direction_and_tab_stops() {
    let d = parse("[p align=c dir=rtl tab_stops=10,20;30 jst=k,sl]x[/p][right]y[/right]");
    let paras: Vec<_> = (d.items().iter())
        .filter_map(|it| match &it.kind {
            ItemKind::Paragraph(p) => Some(p.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(paras[0].alignment, Align::Center);
    assert_eq!(paras[0].direction, luna_text::rich::TextDir::Rtl);
    assert_eq!(paras[0].tab_stops, [10.0, 20.0, 30.0]);
    assert_eq!(paras[0].justify, 1 | 32);
    assert_eq!(paras[1].alignment, Align::Right);
    assert_eq!(d.paragraph_count(), 2);
}

#[wasm_bindgen_test(unsupported = test)]
fn unclosed_tags_stay_open_across_appends() {
    let mut d = RichDoc::new();
    let env = BbcodeEnv::default();
    d.append_text("[b]one ", &env);
    d.append_text("two[/b]three", &env);
    assert_eq!(d.parsed_text(), "one twothree");
    let in_bold =
        (d.items().iter()).position(|it| matches!(&it.kind, ItemKind::Text(t) if t == "one two"));
    let bold = (d.items().iter()).position(|it| matches!(it.kind, ItemKind::Font(_)));
    assert_eq!(d.items()[in_bold.unwrap()].parent, bold.map(|b| b as u32));
}

#[wasm_bindgen_test(unsupported = test)]
fn removing_a_paragraph_shifts_later_characters_and_keeps_their_tags() {
    let mut d = parse("a\n[color=red]bb\ncc[/color]\ndd");
    assert_eq!(d.paragraph_count(), 4);
    d.mark_valid();
    assert!(d.remove_paragraph(1));
    assert_eq!(d.parsed_text(), "a\ncc\ndd");
    assert_eq!(d.paragraph_count(), 3);
    assert_eq!(d.paragraph_char_offset(1), Some(2));
    assert!(!d.remove_paragraph(9));
    assert_eq!(d.first_invalid_line(), 1);
}

#[wasm_bindgen_test(unsupported = test)]
fn clear_resets_the_document_and_the_tag_stack() {
    let mut d = parse("[b]x");
    d.clear();
    assert_eq!(d.paragraph_count(), 1);
    assert_eq!(d.total_character_count(), 0);
    d.append_text("[/b]y", &BbcodeEnv::default());
    assert_eq!(d.parsed_text(), "[/b]y");
}

#[wasm_bindgen_test(unsupported = test)]
fn edits_lower_the_invalid_line_mark() {
    let mut d = parse("a\nb\nc");
    d.mark_valid();
    assert_eq!(d.first_invalid_line(), 3);
    d.add_text("more");
    assert_eq!(d.first_invalid_line(), 2);
    d.mark_valid();
    assert!(d.invalidate_paragraph(0));
    assert_eq!(d.first_invalid_line(), 0);
    assert!(!d.invalidate_paragraph(3));
}

#[wasm_bindgen_test(unsupported = test)]
fn images_count_one_character_and_parse_only_when_found() {
    let found = |path: &str| (path == "ok.png").then_some((7, [16.0, 8.0]));
    let env = BbcodeEnv {
        image: Some(&found),
        ..BbcodeEnv::default()
    };
    let mut d = RichDoc::new();
    d.append_text("a[img]ok.png[/img]b[img]missing.png[/img]c", &env);
    assert_eq!(d.parsed_text(), "a bc");
    assert_eq!(d.total_character_count(), 4);
}

#[wasm_bindgen_test(unsupported = test)]
fn a_changed_texture_resizes_its_images_and_lays_everything_out_again() {
    let found = |path: &str| (path == "ok.png").then_some((7, [16.0, 8.0]));
    let env = BbcodeEnv {
        image: Some(&found),
        ..BbcodeEnv::default()
    };
    let mut d = RichDoc::new();
    d.append_text("a\n[img]ok.png[/img] [img width=8]ok.png[/img]", &env);
    d.mark_valid();
    let sizes = |d: &RichDoc| -> Vec<([f32; 2], [f32; 2])> {
        (d.items().iter())
            .filter_map(|i| match &i.kind {
                ItemKind::Image(img) => Some((img.texture_size, img.size)),
                _ => None,
            })
            .collect()
    };
    let before = [([16.0, 8.0], [16.0, 8.0]), ([16.0, 8.0], [8.0, 4.0])];
    assert_eq!(sizes(&d), before);

    assert!(!d.texture_changed(8, [32.0, 32.0]), "another texture");
    assert_eq!(d.first_invalid_line(), 2);
    assert!(d.texture_changed(7, [32.0, 32.0]));
    let after = [([32.0, 32.0], [32.0, 32.0]), ([32.0, 32.0], [8.0, 8.0])];
    assert_eq!(sizes(&d), after);
    assert_eq!(d.first_invalid_line(), 0);

    d.mark_valid();
    assert!(!d.texture_changed(7, [32.0, 32.0]), "the same size");
    assert_eq!(d.first_invalid_line(), 2);
}
