//! How long cutting a Chinese font to a package's characters takes and how large the cut font
//! is, a gate run in release with `--ignored`:
//! `taskset -c 0-11 cargo test --release -p luna-scene --test speed -- --ignored --nocapture`.
#![cfg(not(target_arch = "wasm32"))]

use std::collections::BTreeSet;
use std::hint::black_box;
use std::time::Instant;

/// Twice what the Intel Core i5-14490F measured on its P-cores (`taskset -c 0-11`): a cut takes
/// 0.286 ms, the median of seven runs' medians, each run 250 cuts and about 72 ms, and the cut
/// font is 63,596 bytes. Both are under the ceilings of 400 ms and 220 KB.
const GATE_MS: f64 = 0.57;
const GATE_BYTES: usize = 127_192;

/// A whole Chinese face with TrueType outlines: the system's Droid Sans Fallback, 4 MB.
const FONT: &str = "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf";
/// The Chinese text a game built as the demo ships: luna-ui's own table, and the demo panel's
/// wording, which luna-ui's switch gate holds. Everything else in the two files is ASCII.
const TEXT: [&str; 2] = [
    include_str!("../../luna-ui/strings/zh-CN.strings.toml"),
    include_str!("../../luna-ui/tests/i18n_speed.rs"),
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

    // The median over 7 runs of the milliseconds one cut takes, each run 250 cuts.
    const CUTS: u32 = 250;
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
