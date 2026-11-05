use std::time::Duration;

use luna_platform::{Instant, Time};

#[test]
fn a_new_clock_has_no_elapsed_time_and_no_frames() {
    let time = Time::new(Instant::now());
    assert_eq!(time.delta, Duration::ZERO);
    assert_eq!(time.elapsed, Duration::ZERO);
    assert_eq!(time.frame, 0);
}

#[test]
fn each_tick_measures_the_delta_since_the_previous_tick_and_accumulates_elapsed() {
    let start = Instant::now();
    let mut time = Time::new(start);

    time.tick(start + Duration::from_millis(16));
    assert_eq!(time.delta, Duration::from_millis(16));
    assert_eq!(time.elapsed, Duration::from_millis(16));
    assert_eq!(time.frame, 1);

    time.tick(start + Duration::from_millis(50));
    assert_eq!(time.delta, Duration::from_millis(34));
    assert_eq!(time.elapsed, Duration::from_millis(50));
    assert_eq!(time.frame, 2);
}

#[test]
fn delta_seconds_is_the_delta_as_f32_seconds() {
    let start = Instant::now();
    let mut time = Time::new(start);
    time.tick(start + Duration::from_millis(250));
    assert_eq!(time.delta_secs(), 0.25);
}
