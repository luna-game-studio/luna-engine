//! Costs of child Worlds: a host frame with N children stepped in it, and making a child as a
//! clone of a host World of E entities. Medians of 7 runs.

use std::time::Instant;

use luna_app::App;
use luna_ecs::component;
use multi_world_models::*;

component! {
    /// Filler rows for the clone measurement.
    pub struct Filler { pub a: [f32; 4], pub b: u64 }
}

fn host() -> App {
    let mut app = App::new();
    app.add_module(Game).unwrap();
    app.add_module(Worlds::new().kind("sim", |app| app.add_module(Game)))
        .unwrap();
    app
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn main() {
    println!("children | host frame us | per child us");
    let mut base = 0.0;
    for n in [0, 1, 4, 16, 64] {
        let runs = (0..7)
            .map(|_| {
                let mut app = host();
                for _ in 0..n {
                    create(&mut app, "sim", RUN_FRAME).unwrap();
                }
                for _ in 0..100 {
                    app.update();
                }
                let frames = 2000;
                let t = Instant::now();
                for _ in 0..frames {
                    app.update();
                }
                t.elapsed().as_secs_f64() * 1e6 / frames as f64
            })
            .collect();
        let us = median(runs);
        if n == 0 {
            base = us;
        }
        let per = if n == 0 { 0.0 } else { (us - base) / n as f64 };
        println!("{n} | {us:.2} | {per:.2}");
    }

    println!("host entities | snapshot MB | clone into a new child ms");
    for e in [10_000, 100_000] {
        let mut mb = 0.0;
        let runs = (0..7)
            .map(|_| {
                let mut app = host();
                app.world.register::<Filler>();
                for i in 0..e {
                    let f = Filler {
                        a: [i as f32; 4],
                        b: i as u64,
                    };
                    app.world.spawn((f,));
                }
                mb = app.world.snapshot(false).len() as f64 / 1e6;
                let t = Instant::now();
                let c = clone_host(&mut app, "sim", RUN_MANUAL).unwrap();
                let ms = t.elapsed().as_secs_f64() * 1e3;
                assert!(with(&app.world, c, |_| ()).is_some());
                ms
            })
            .collect();
        println!("{e} | {mb:.1} | {:.2}", median(runs));
    }
}
