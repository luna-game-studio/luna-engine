//! What a fixed step costs per virtual character as characters multiply. Each character only
//! collides with the characters near it, so the cost per character stays flat; checking every
//! other character would make it grow with their number.
//! Gate: per character, a step with 4096 characters costs at most twice one with 512.
//!
//! Run with `cargo test --release -p luna-physics-module --test character_cost -- --ignored --nocapture`.

#![allow(clippy::disallowed_methods, reason = "a timing gate reads the clock")]

use std::time::Instant;

use luna_app::App;
use luna_physics_module::PhysicsModule;
use luna_physics_module::character::create_character;
use serde_json::json;

const FRAMES: usize = 20;

/// `n` virtual characters on a grid 3 m apart, high in the air: they fall without touching
/// anything, so every step does the same work.
fn scene(n: u32) -> App {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    let side = (n as f32).sqrt().ceil() as u32;
    for i in 0..n {
        let at = [3.0 * (i % side) as f32, 1000.0, 3.0 * (i / side) as f32];
        create_character(&mut app.registry, &json!({"position": at})).unwrap();
    }
    app
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Median microseconds per character of one fixed step with `n` characters.
fn per_character_us(n: u32) -> f64 {
    let app = scene(n);
    let mut steps = Vec::new();
    for frame in 0..FRAMES + 3 {
        let mut physics = luna_physics_module::physics_of_mut(&app.registry).unwrap();
        let start = Instant::now();
        physics.run_step(1.0 / 60.0, frame as u64);
        if frame >= 3 {
            steps.push(start.elapsed().as_secs_f64() * 1.0e6 / n as f64);
        }
    }
    let us = median(steps);
    println!("{n:>5} characters | step {us:7.2} µs per character");
    us
}

#[test]
#[ignore = "benchmark: run with --release --ignored --nocapture"]
fn character_step_cost_per_character_stays_flat_as_characters_multiply() {
    let few = per_character_us(512);
    let many = per_character_us(4096);
    assert!(
        many <= 2.0 * few,
        "a step costs {many:.2} µs per character with 4096 characters, {few:.2} with 512 (gate 2x)"
    );
}
