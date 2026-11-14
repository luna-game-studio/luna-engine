//! How long `text` takes, a gate run in release with `--ignored`. The gates are twice the medians
//! measured on an Intel Core i5-14490F with no other test running (plain 65 ns, placeholder
//! 156 ns, plural 140 ns), under a ceiling of 1 µs for each kind of message.

mod common;

use std::hint::black_box;
use std::time::Instant;

use common::*;
use luna_i18n::{Args, args, text};

const EN: &str = r#"
[menu.start]
text = "Start"

[demo.layout.row]
text = "Row {index} of a long list that scrolls"

[hud.keys]
one = "You found {count} key."
other = "You found {count} keys."
"#;

/// The median over 7 runs of the nanoseconds one call of `f` takes.
fn median_ns(mut f: impl FnMut() -> String) -> f64 {
    const CALLS: u32 = 100_000;
    let mut runs: Vec<f64> = (0..7)
        .map(|_| {
            let start = Instant::now();
            for _ in 0..CALLS {
                black_box(f());
            }
            start.elapsed().as_nanos() as f64 / CALLS as f64
        })
        .collect();
    runs.sort_by(f64::total_cmp);
    runs[3]
}

#[test]
#[ignore = "a timing gate: run in release with --ignored"]
fn text_resolves_plain_placeholder_and_plural_messages_within_the_gate() {
    let app = app_with("speed", &[("strings/en.strings.toml", EN)]);
    let w = &app.registry;
    assert_eq!(text(w, "menu.start", Args::default()), "Start");
    let plain = median_ns(|| text(w, black_box("menu.start"), Args::default()));
    let placeholder = median_ns(|| text(w, black_box("demo.layout.row"), args! { index: 7 }));
    let plural = median_ns(|| text(w, black_box("hud.keys"), args! { count: 3 }));
    println!("text: plain {plain:.1} ns, placeholder {placeholder:.1} ns, plural {plural:.1} ns");
    for (what, ns, gate) in [
        ("plain", plain, 130.0),
        ("placeholder", placeholder, 310.0),
        ("plural", plural, 280.0),
    ] {
        assert!(ns <= gate, "{what}: {ns:.1} ns, over the gate of {gate} ns");
    }
}
