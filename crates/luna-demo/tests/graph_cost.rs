//! What building the demo frame's render graph costs on the CPU (null backend, 1280 x 720).

use luna::luna_renderer::{Backend, RendererConfig, RendererHandle, Target};

#[test]
#[ignore = "benchmark: run with --release --ignored --nocapture"]
fn the_demo_frame_graph_builds_in_at_most_30_microseconds() {
    let mut app = luna_demo::app(RendererConfig {
        target: Target::Offscreen {
            width: 1280,
            height: 720,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    });
    let renderer = app.world.resource::<RendererHandle>().unwrap().clone();
    let mut times = vec![];
    for frame in 0..300 {
        app.update();
        let stats = renderer.with(|r| r.stats()).unwrap();
        if frame >= 20 {
            times.push(stats["graph_build_us"].as_f64().unwrap());
        }
    }
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    let passes = renderer
        .with(|r| {
            r.describe_frame().unwrap()["passes"]
                .as_array()
                .unwrap()
                .len()
        })
        .unwrap();
    println!(
        "graph build: median {median:.2} us, min {:.2} us, max {:.2} us over {} frames; {passes} passes",
        times[0],
        times[times.len() - 1],
        times.len()
    );
    assert!(
        median <= 30.0,
        "graph build took {median:.2} us (gate 30 us)"
    );
}
