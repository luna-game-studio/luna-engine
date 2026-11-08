//! Installed fonts looked up by family, weight, stretch and italic, as Godot's system font.
//! Machines without fonts skip the checks.
#![cfg(feature = "system-fonts")]

use luna_text::FontDb;

const MISSING: &str = "No Such Family 7f3a";

#[test]
fn names_are_tried_in_order_until_one_is_installed() {
    let mut db = FontDb::new();
    assert_eq!(db.load_system_font(&[MISSING], 400, 100, false), None);
    assert!(db.is_empty());
    let Some(font) = db.load_system_font(&[MISSING, "sans-serif"], 400, 100, false) else {
        eprintln!("no sans-serif system font");
        return;
    };
    assert_ne!(db.glyph_index(font, 'a'), 0);
}

#[test]
fn the_face_nearest_the_requested_style_is_chosen() {
    let mut db = FontDb::new();
    let Some(regular) = db.load_system_font(&["sans-serif"], 400, 100, false) else {
        eprintln!("no sans-serif system font");
        return;
    };
    let family = db.info(regular).family.clone();
    assert!(!db.info(regular).italic);
    let bold_italic = db.load_system_font(&[&family], 700, 100, true).unwrap();
    assert_eq!(db.info(bold_italic).family, family);
    // A static bold italic face, or the variable face set to the requested axes.
    let info = db.info(bold_italic);
    let variations = &db.settings(bold_italic).variations;
    assert!(info.weight >= 600 || variations.contains(&(*b"wght", 700.0)));
    assert!(info.italic || variations.contains(&(*b"ital", 1.0)));
}
