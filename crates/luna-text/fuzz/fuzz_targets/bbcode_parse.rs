//! Random BBCode appended in pieces to a rich-text document, then a paragraph removed and the
//! document laid out: parsing never panics, every item's enclosing tag comes before it and
//! encloses it, paragraphs start in order, the character count matches the items, and layout
//! covers every paragraph.

#![no_main]

use libfuzzer_sys::fuzz_target;
use luna_text::FontDb;
use luna_text::rich::{BbcodeEnv, ItemKind, LayoutEnv, RichDoc, RichLayout};

const FONT: &[u8] = include_bytes!("../../tests/fonts/Inter_Regular.woff2");
// Decoding the font once keeps runs fast.
static FONTS: std::sync::OnceLock<(FontDb, luna_text::FontId)> = std::sync::OnceLock::new();

fn check(d: &RichDoc) {
    let items = d.items();
    let mut chars = 0;
    for (i, it) in items.iter().enumerate() {
        let i = i as u32;
        if let Some(p) = it.parent {
            assert!(p < i && items[p as usize].end > i, "item {i} outside its tag {p}");
        }
        assert!(it.end > i && it.end as usize <= items.len());
        assert_eq!(it.char_ofs, chars, "item {i}");
        chars += match &it.kind {
            ItemKind::Text(t) => t.chars().count() as u32,
            ItemKind::Image(_) | ItemKind::Newline => 1,
            _ => 0,
        };
    }
    assert_eq!(chars, d.total_character_count());
    let starts: Vec<u32> = d.lines().iter().flatten().copied().collect();
    assert!(starts.windows(2).all(|w| w[0] < w[1]), "{starts:?}");
    assert!(d.paragraph_count() >= 1);
}

fuzz_target!(|data: &[u8]| {
    let image = |p: &str| (!p.is_empty()).then_some((1, [8.0, 4.0]));
    let effect = |n: &str| n == "fx";
    let env = BbcodeEnv {
        image: Some(&image),
        font: Some(&|p: &str| (p == "f").then_some(9)),
        effect: Some(&effect),
        ..BbcodeEnv::default()
    };
    let text = String::from_utf8_lossy(data);
    let mut d = RichDoc::new();
    let cut = text.char_indices().nth(text.chars().count() / 2).map_or(0, |(i, _)| i);
    d.append_text(&text[..cut], &env);
    check(&d);
    d.append_text(&text[cut..], &env);
    check(&d);
    let (db, font) = FONTS.get_or_init(|| {
        let mut db = FontDb::new();
        let font = db.load(FONT.to_vec()).unwrap()[0];
        (db, font)
    });
    let font = *font;
    let mut l = RichLayout::default();
    l.update(&mut d, db, &LayoutEnv::new(font, 16.0), 120.0);
    assert_eq!(l.paras.len(), d.paragraph_count());
    if let Some(&b) = data.first() {
        d.remove_paragraph(b as usize % d.paragraph_count());
        check(&d);
        l.update(&mut d, db, &LayoutEnv::new(font, 16.0), 80.0);
        assert_eq!(l.paras.len(), d.paragraph_count());
    }
});
