//! What an idle docs server costs the frame. Gated in release builds:
//! `taskset -c 0-11 cargo test --release -p luna-docs-http --test idle_cost -- --ignored --nocapture`.

use std::time::Instant;

use luna_app::App;
use luna_docs_http::DocsHttp;

const FRAMES: u32 = 100_000;

/// The cheapest of a few runs of `FRAMES` updates, in nanoseconds per frame.
fn frame_ns(app: &mut App) -> f64 {
    (0..7)
        .map(|_| {
            let start = Instant::now();
            for _ in 0..FRAMES {
                app.update();
            }
            start.elapsed().as_secs_f64() * 1e9 / f64::from(FRAMES)
        })
        .fold(f64::MAX, f64::min)
}

#[test]
#[ignore = "timing gate; run in release"]
fn an_idle_docs_server_costs_the_frame_next_to_nothing() {
    let mut bare = App::new();
    let mut serving = App::new();
    serving.add_module(DocsHttp::default()).unwrap();
    let (base, with) = (frame_ns(&mut bare), frame_ns(&mut serving));
    println!(
        "docs_http idle: {base:.0} ns per frame without, {with:.0} ns with the server ({:.0} ns more)",
        with - base
    );
    if !cfg!(debug_assertions) {
        assert!(
            with - base < 500.0,
            "an idle server costs {:.0} ns per frame",
            with - base
        );
    }
}
