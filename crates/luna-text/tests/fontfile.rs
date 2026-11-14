//! Font file loading oracles (Godot `test_fontfile.cpp`).

use std::collections::BTreeMap;

use luna_text::FontDb;
use wasm_bindgen_test::wasm_bindgen_test;

const HEBREW: &[u8] = include_bytes!("fonts/NotoSansHebrew_Regular.woff2");

fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

#[wasm_bindgen_test(unsupported = test)]
fn dynamic_font_getters_come_from_the_file() {
    let mut db = FontDb::new();
    let ids = db.load(HEBREW.to_vec()).expect("woff2 loads");
    assert_eq!(ids.len(), 1);
    let font = ids[0];

    let info = db.info(font);
    assert_eq!(info.family, "Noto Sans Hebrew");
    assert_eq!(info.style, "Regular");
    assert_eq!(info.weight, 400);
    assert_eq!(info.stretch, 100);
    assert!(db.settings(font).features.is_empty());

    let en: BTreeMap<String, String> = [
        ("copyright", "Copyright 2024 The Noto Project Authors (https://github.com/notofonts/hebrew)"),
        ("family_name", "Noto Sans Hebrew"),
        ("subfamily_name", "Regular"),
        ("unique_identifier", "3.001;GOOG;NotoSansHebrew-Regular"),
        ("full_name", "Noto Sans Hebrew Regular"),
        ("version", "Version 3.001"),
        ("postscript_name", "NotoSansHebrew-Regular"),
        ("trademark", "Noto is a trademark of Google Inc."),
        ("manufacturer", "Google LLC"),
        ("designer", "Ben Nathan"),
        ("description", "Designed by Ben Nathan"),
        ("vendor_url", "http://www.google.com/get/noto/"),
        ("designer_url", "https://hafontia.com/"),
        (
            "license",
            "This Font Software is licensed under the SIL Open Font License, Version 1.1. This Font Software is distributed on an \"AS IS\" BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied. See the SIL Open Font License for the specific language, permissions and limitations governing your use of this Font Software.",
        ),
        ("license_url", "http://scripts.sil.org/OFL"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    // Languages are full BCP-47 tags: Windows language 0x0409 is en-US.
    let expected = BTreeMap::from([("en-US".to_string(), en)]);
    assert_eq!(info.names, expected);

    let m = db.metrics(font, 10.0);
    assert!(approx(m.height, 14.0), "{m:?}");
    assert!(approx(m.ascent, 11.0), "{m:?}");
    assert!(approx(m.descent, 3.0), "{m:?}");
    assert!(approx(m.underline_position, 1.25), "{m:?}");
    assert!(approx(m.underline_thickness, 0.5), "{m:?}");
    let m = db.metrics(font, 100.0);
    assert!(approx(m.height, 137.0), "{m:?}");
    assert!(approx(m.ascent, 107.0), "{m:?}");
    assert!(approx(m.descent, 30.0), "{m:?}");
    assert!(approx(m.underline_position, 12.5), "{m:?}");
    assert!(approx(m.underline_thickness, 5.0), "{m:?}");
}

const INTER: &[u8] = include_bytes!("fonts/Inter_Regular.woff2");

#[wasm_bindgen_test(unsupported = test)]
fn invalid_data_loads_no_font() {
    let mut db = FontDb::new();
    assert!(db.load(Vec::new()).is_err());
    assert!(db.load(b"nofonthasthisname".to_vec()).is_err());
    assert!(db.load(b"wOF2 truncated".to_vec()).is_err());
    let ids = db.load(INTER.to_vec()).unwrap();
    assert_eq!(ids.len(), 1);
    assert_eq!(db.len(), 1, "failed loads leave no faces behind");
}

#[wasm_bindgen_test(unsupported = test)]
fn unloading_a_face_drops_its_data_and_keeps_the_other_ids() {
    const TTF: &[u8] = include_bytes!("fonts/inter_subset.ttf");
    let mut db = FontDb::new();
    let hebrew = db.load(HEBREW.to_vec()).unwrap()[0];
    let inter = db.load(TTF.to_vec()).unwrap()[0];
    let held = db.data_bytes();
    assert!(held > TTF.len(), "the decompressed WOFF2 and the TTF");
    assert_ne!(db.glyph_index(hebrew, '\u{05d0}'), 0);

    db.unload(hebrew);
    assert_eq!(db.data_bytes(), TTF.len(), "only the other face's file");
    assert_eq!(db.glyph_index(hebrew, '\u{05d0}'), 0, "no glyphs");
    assert_eq!(db.metrics(hebrew, 16.0).height, 0.0, "no metrics");
    assert_eq!(
        db.info(hebrew).family,
        "Noto Sans Hebrew",
        "it keeps its names"
    );
    assert_eq!(db.len(), 2, "its id stays allocated");
    let mut zwj = luna_text::Paragraph::new();
    zwj.add_text("\u{200d}", luna_text::TextStyle::new(hebrew, 16.0));
    assert_eq!(zwj.shape(&db).width, 0.0, "text in it shapes to nothing");
    assert_ne!(
        db.glyph_index(inter, 'a'),
        0,
        "the other face keeps its data"
    );
    let again = db.load(HEBREW.to_vec()).unwrap()[0];
    assert!(again != hebrew && again != inter, "a new id");
    assert_eq!(db.data_bytes(), held);
}

#[wasm_bindgen_test(unsupported = test)]
fn created_font_file_has_names_and_glyphs() {
    let mut db = FontDb::new();
    let font = db.load(INTER.to_vec()).unwrap()[0];

    assert_eq!(db.info(font).family, "Inter");
    assert_eq!(db.info(font).style, "Regular");

    for ch in ['a', 'b', '\u{0103}', '\u{03a8}', '\u{0416}', '&'] {
        assert_ne!(db.glyph_index(font, ch), 0, "{ch:?} has a glyph");
    }
    for ch in ['\u{4416}', '\u{5555}', '\u{2901}'] {
        assert_eq!(db.glyph_index(font, ch), 0, "{ch:?} has no glyph");
    }
}
