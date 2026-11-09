//! Rich-text paragraph layout: line and paragraph heights, wrapping, indents and list
//! prefixes, drop caps, tables, images, alignment, tab stops, invalidation, budgets, queries and
//! what is drawn when scrolled.

use luna_text::rich::{
    Align, BbcodeEnv, ImageItem, ItemKind, LayoutEnv, RichDoc, RichLayout, View,
};
use luna_text::{BreakFlags, FontDb, FontId, Paragraph, TextStyle};
use wasm_bindgen_test::wasm_bindgen_test;

const INTER: &[u8] = include_bytes!("fonts/Inter_Regular.woff2");

fn font() -> (FontDb, FontId) {
    let mut db = FontDb::new();
    let id = db.load(INTER.to_vec()).unwrap()[0];
    (db, id)
}

fn width_of(db: &FontDb, font: FontId, s: &str) -> f32 {
    let mut p = Paragraph::new();
    p.add_text(s, TextStyle::new(font, 16.0));
    p.shape(db).width
}

fn laid(bbcode: &str, width: f32) -> (FontDb, FontId, RichDoc, RichLayout) {
    let (db, f) = font();
    let mut d = RichDoc::new();
    d.append_text(bbcode, &BbcodeEnv::default());
    let mut l = RichLayout::default();
    l.update(&mut d, &db, &LayoutEnv::new(f, 16.0), width);
    (db, f, d, l)
}

#[wasm_bindgen_test(unsupported = test)]
fn paragraphs_stack_their_lines_with_the_separations() {
    let (db, f) = font();
    let line = db.metrics(f, 16.0);
    let line = line.ascent + line.descent;
    let mut d = RichDoc::new();
    d.add_text("one\ntwo");
    let mut l = RichLayout::default();
    let mut env = LayoutEnv::new(f, 16.0);
    env.line_separation = 3.0;
    env.paragraph_separation = 5.0;
    l.update(&mut d, &db, &env, 500.0);
    assert_eq!(l.line_count(), 2);
    assert_eq!(l.paragraph_offset(1), line + 3.0 + 5.0);
    assert_eq!(l.content_height(), (2.0 * (line + 3.0 + 5.0)).trunc());
}

#[wasm_bindgen_test(unsupported = test)]
fn text_wraps_at_the_width_unless_autowrap_is_off() {
    let text = "This is a long text that should be wrapped and exceeds minimum size.";
    let (db, f, mut d, mut l) = laid(text, 50.0);
    assert!(l.line_count() > 3, "{}", l.line_count());
    assert!(l.content_width() <= 50.0);
    let natural = width_of(&db, f, text);
    assert!((l.natural_width() - natural.ceil()).abs() <= 1.0);
    let mut env = LayoutEnv::new(f, 16.0);
    env.breaks = BreakFlags::MANDATORY;
    l.update(&mut d, &db, &env, 50.0);
    assert_eq!(l.line_count(), 1);
    assert!(l.content_width() > 50.0);
}

#[wasm_bindgen_test(unsupported = test)]
fn indents_and_list_rows_start_after_their_margin_and_prefix() {
    let (db, f, _, l) = laid("[indent]x[/indent]\n[ol]a\nb[/ol]", 500.0);
    let tab = width_of(&db, f, " ") * 4.0;
    assert!(
        (l.paras[0].offset[0] - tab).abs() < 0.01,
        "{:?}",
        l.paras[0].offset
    );
    // Rows indent by the widest prefix of their list.
    let prefix = width_of(&db, f, "1. ").max(width_of(&db, f, "2. "));
    let row = l.paras[1].offset[0];
    assert!((row - (tab + prefix)).abs() < 0.5, "{row}");
    assert_eq!(l.paras[2].offset[0], row, "rows align");
    assert!(l.paras[1].prefix.is_some());
}

#[wasm_bindgen_test(unsupported = test)]
fn alignment_places_lines_within_the_width() {
    let (_, _, _, l) = laid("[center]ab[/center]\n[right]ab[/right]\nab", 300.0);
    let len = l.paras[2].lines[0].width;
    assert_eq!(
        l.line_x(0, 0, 300.0, false, 0.0),
        ((300.0 - len) / 2.0).floor()
    );
    assert_eq!(l.line_x(1, 0, 300.0, false, 0.0), 300.0 - len);
    assert_eq!(l.line_x(2, 0, 300.0, false, 0.0), 0.0);
    assert_eq!(l.paras[0].alignment, Align::Center);
}

#[wasm_bindgen_test(unsupported = test)]
fn paragraph_tab_stops_place_text_after_tabs() {
    let (_, _, d, l) = laid("[p tab_stops=100]a\tb[/p]", 500.0);
    let v = View::new([500.0, 100.0]);
    let draws = l.draws(&d, &v);
    let b = draws
        .glyphs
        .iter()
        .find(|g| g.glyph.cluster.start == 2)
        .unwrap();
    assert!((b.at[0] - 100.0).abs() < 1.0, "{}", b.at[0]);
}

#[wasm_bindgen_test(unsupported = test)]
fn edits_reshape_only_the_paragraphs_from_the_invalid_mark() {
    let (db, f) = font();
    let env = LayoutEnv::new(f, 16.0);
    let mut d = RichDoc::new();
    d.add_text("a\nb\nc");
    let mut l = RichLayout::default();
    assert_eq!(l.update(&mut d, &db, &env, 300.0), 3);
    assert_eq!(l.update(&mut d, &db, &env, 300.0), 0, "nothing changed");
    d.add_text("more");
    assert_eq!(l.update(&mut d, &db, &env, 300.0), 1);
    assert_eq!(
        l.update(&mut d, &db, &env, 120.0),
        0,
        "a new width wraps again only"
    );
    let mut other = env.clone();
    other.sizes = [20.0; 5];
    assert_eq!(
        l.update(&mut d, &db, &other, 120.0),
        3,
        "new fonts reshape everything"
    );
}

#[wasm_bindgen_test(unsupported = test)]
fn line_and_character_queries_follow_the_wrapped_lines() {
    let (_, _, _, l) = laid("first\nsecond line that wraps here", 80.0);
    let lines = l.line_count();
    assert!(lines >= 3);
    // The newline counts as the paragraph's last character.
    assert_eq!(l.line_range(0), (0, 6));
    assert_eq!(l.character_paragraph(7), 1);
    assert_eq!(l.character_line(0), 0);
    assert_eq!(l.character_line(7), 1);
    assert_eq!(l.line_offset(1), l.paragraph_offset(1));
    assert_eq!(l.line_range(lines + 5), (0, 0));
}

#[wasm_bindgen_test(unsupported = test)]
fn scrolling_draws_from_the_first_paragraph_that_shows() {
    let text = (0..30)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let (_, _, d, l) = laid(&text, 300.0);
    let mut v = View::new([300.0, 100.0]);
    let all = l.draws(&d, &v);
    assert!(all.visible_paragraphs < 30);
    let top = all.glyphs[0].at[1];
    v.scroll = l.paragraph_offset(10);
    let scrolled = l.draws(&d, &v);
    assert_eq!(
        scrolled.glyphs[0].at[1], top,
        "paragraph 10 now draws at the top"
    );
    let first = scrolled.glyphs[0].item;
    assert_eq!(
        d.items()[first as usize].char_ofs,
        d.paragraph_char_offset(10).unwrap()
    );
}

#[wasm_bindgen_test(unsupported = test)]
fn vertical_alignment_centres_short_content() {
    let (_, _, d, l) = laid("x", 300.0);
    let mut v = View::new([300.0, 200.0]);
    let top = l.draws(&d, &v).glyphs[0].at[1];
    v.v_align = 1;
    let centred = l.draws(&d, &v).glyphs[0].at[1];
    let free = 200.0 - l.content_height();
    assert_eq!(centred - top, free / 2.0);
}

#[wasm_bindgen_test(unsupported = test)]
fn lines_beside_a_drop_cap_start_after_it() {
    let text = "[dropcap font_size=48]O[/dropcap]nce upon a time there was a long paragraph \
                that wraps over many lines beside and below its drop cap.";
    let (_, _, d, l) = laid(text, 200.0);
    let p = &l.paras[0];
    let dc = p.dropcap.as_ref().expect("the paragraph has a drop cap");
    let [w, h] = dc.size();
    assert!(w > 20.0 && h > 40.0, "{w} x {h}");
    let line = p.lines[0].ascent + p.lines[0].descent;
    assert_eq!(dc.lines, (h / line) as usize, "lines that fit beside it");
    let drawn = l.draws(&d, &View::new([200.0, 400.0]));
    let x = |i: usize| drawn.lines[i].rect[0];
    assert_eq!(x(0), w);
    assert_eq!(
        x(dc.lines),
        w,
        "the line reaching below it still starts after it"
    );
    assert_eq!(x(dc.lines + 1), 0.0);
    // The drop cap draws first, at the paragraph's corner, styled by its own item.
    let first = &drawn.glyphs[0];
    let item = d.items()[first.item as usize].kind.clone();
    assert!(matches!(item, ItemKind::Dropcap(_)), "{item:?}");
    assert_eq!(first.at[0], 0.0);
}

#[wasm_bindgen_test(unsupported = test)]
fn table_cells_fill_their_columns_row_by_row() {
    let text = "[table=2][cell]a[/cell][cell]bb[/cell][cell]ccc[/cell][cell]d[/cell][/table]";
    let (db, f, d, l) = laid(text, 400.0);
    let t = &l.paras[0].tables[0];
    assert_eq!((t.columns.len(), t.rows.len()), (2, 2));
    let line = db.metrics(f, 16.0);
    let line = line.ascent + line.descent;
    assert_eq!(t.rows[0], line + 3.0, "a line and the row separation");
    assert_eq!(t.size[1], t.rows[0] + t.rows[1]);
    // Words that cannot wrap keep each column at its widest cell.
    let w = |s: &str| width_of(&db, f, s).ceil();
    assert_eq!(t.columns, vec![w("ccc"), w("bb")]);
    assert_eq!(t.size[0], 6.0 + w("ccc") + w("bb"));
    let drawn = l.draws(&d, &View::new([400.0, 200.0]));
    assert_eq!(drawn.cells.len(), 4);
    let x = |c: usize| drawn.cells[c].rect[0];
    assert_eq!(x(0), x(2));
    assert_eq!(x(1) - x(0), t.columns[0] + 3.0);
    assert!(drawn.cells[2].rect[1] > drawn.cells[0].rect[1]);
    // Characters run through the cells in order.
    let chars: Vec<u32> = (drawn.glyphs.iter())
        .filter(|g| g.glyph.font.is_some() && g.glyph.advance > 0.0)
        .map(|g| g.char)
        .collect();
    assert_eq!(chars, vec![0, 1, 2, 3, 4, 5, 6]);
    assert_eq!(l.paras[0].char_count, 7);
}

#[wasm_bindgen_test(unsupported = test)]
fn images_draw_in_their_laid_out_rect() {
    let (db, f) = font();
    let mut d = RichDoc::new();
    d.add_text("a");
    let img = ImageItem {
        image: 7,
        texture_size: [10.0, 20.0],
        width: 30.0,
        ..ImageItem::default()
    };
    assert!(d.add_image(img));
    let mut l = RichLayout::default();
    l.update(&mut d, &db, &LayoutEnv::new(f, 16.0), 300.0);
    let drawn = l.draws(&d, &View::new([300.0, 200.0]));
    let o = &drawn.objects[0];
    assert_eq!(o.item, 2);
    assert_eq!((o.rect[2], o.rect[3]), (30.0, 60.0));
    assert_eq!(o.rect[0], width_of(&db, f, "a"));
}

#[wasm_bindgen_test(unsupported = test)]
fn a_budget_lays_out_some_paragraphs_per_call() {
    let (db, f) = font();
    let mut d = RichDoc::new();
    let rows: Vec<&str> = (0..10).map(|_| "0123456789").collect();
    d.add_text(&rows.join("\n"));
    let mut l = RichLayout::default();
    let env = LayoutEnv::new(f, 16.0);
    assert_eq!(l.update_some(&mut d, &db, &env, 300.0, 25), (3, false));
    assert_eq!(l.paras.len(), 3);
    assert_eq!(l.update_some(&mut d, &db, &env, 300.0, 25), (3, false));
    assert_eq!(l.paras.len(), 6);
    assert_eq!(l.update_some(&mut d, &db, &env, 300.0, 1000), (4, true));
    assert_eq!(l.paras[9].char_offset, 99);
}

#[wasm_bindgen_test(unsupported = test)]
fn words_paragraphs_and_the_text_of_a_range() {
    let (_, _, d, l) = laid("hello brave world\n[b]second[/b] line", 300.0);
    assert_eq!(l.word_at(7), Some(6..11));
    assert_eq!(l.paragraph_range(3), Some(0..18));
    assert_eq!(l.paragraph_range(20), Some(18..29));
    assert_eq!(d.text_range(6, 24), "brave world\nsecond");
}
