//! How long cutting a Chinese font to a package's characters takes and how large the cut font
//! is, a gate run in release with `--ignored`:
//! `taskset -c 0-11 cargo test --release -p luna-scene --test speed -- --ignored --nocapture`.
#![cfg(not(target_arch = "wasm32"))]

use std::collections::BTreeSet;
use std::hint::black_box;
use std::time::Instant;

/// Twice what the Intel Core i5-14490F measured on its P-cores (`taskset -c 0-11`) for the demo's
/// font: a cut takes 30.6 ms, the median of five runs' medians (27.6 to 43.3 ms; each run seven
/// times 20 cuts, at a load average of 14 to 25 from other builds), nearly all of it decoding the
/// WOFF2, and the cut font is 105,460 bytes. Both are under the ceilings of 400 ms and 220 KB.
const GATE_MS: f64 = 61.2;
const GATE_BYTES: usize = 210_920;

/// The demo's Chinese face: Noto Sans CJK SC cut to GB 2312, TrueType outlines, as WOFF2, which
/// a cut decodes first.
const FONT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../examples/fps-and-replay/assets/fonts/NotoSansCJKsc-Regular-subset.woff2"
);
/// The text a package of the demo carries: its own tables and luna-ui's, in both languages.
const TEXT: [&str; 4] = [
    include_str!("../../../examples/fps-and-replay/assets/strings/en.strings"),
    include_str!("../../../examples/fps-and-replay/assets/strings/zh-CN.strings"),
    include_str!("../../luna-ui/strings/en.strings"),
    include_str!("../../luna-ui/strings/zh-CN.strings"),
];

#[test]
#[ignore = "a timing gate: run in release with --ignored"]
#[allow(clippy::disallowed_methods)] // a timing gate reads the wall clock
fn cutting_a_chinese_font_to_a_game_s_characters_stays_within_its_gate() {
    let font = std::fs::read(FONT)
        .unwrap_or_else(|e| panic!("the gate cuts {FONT}, which could not be read: {e}"));
    // The characters a cook keeps: the tables' and its base set.
    let text = TEXT.iter().flat_map(|t| t.chars());
    let keep: BTreeSet<char> = text.chain(luna_scene::base_set()).collect();
    let hanzi = keep
        .iter()
        .filter(|c| ('\u{4e00}'..='\u{9fff}').contains(*c));
    let (hanzi, keep) = (hanzi.count(), keep.iter().collect::<String>());

    // The median over 7 runs of the milliseconds one cut takes, each run 20 cuts.
    const CUTS: u32 = 20;
    let made = luna_text::cut(&font, 0, &keep).unwrap();
    let mut runs: Vec<f64> = (0..7)
        .map(|_| {
            let start = Instant::now();
            for _ in 0..CUTS {
                black_box(luna_text::cut(black_box(&font), 0, &keep).unwrap());
            }
            start.elapsed().as_secs_f64() * 1000.0 / CUTS as f64
        })
        .collect();
    runs.sort_by(f64::total_cmp);
    let ms = runs[3];
    println!(
        "cut {} bytes to {hanzi} hanzi of {} characters: {} bytes, lacking {}, median {ms:.3} ms \
         ({:.3} to {:.3})",
        font.len(),
        keep.chars().count(),
        made.data.len(),
        made.lacking.chars().count(),
        runs[0],
        runs[6]
    );
    assert!(ms <= GATE_MS, "{ms:.3} ms, over the gate of {GATE_MS} ms");
    let bytes = made.data.len();
    assert!(bytes <= GATE_BYTES, "{bytes} bytes, over {GATE_BYTES}");
}
