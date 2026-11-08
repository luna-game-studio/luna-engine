use std::path::PathBuf;

use luna_platform::{Ime, Input, InputEvent, TouchPhase};
use serde_json::json;
use winit::dpi::PhysicalPosition;
use winit::event::{DeviceId, Touch, WindowEvent};

fn touch(id: u64, phase: TouchPhase, x: f32, y: f32) -> InputEvent {
    InputEvent::Touch { id, phase, x, y }
}

fn gestures(input: &Input) -> Vec<&InputEvent> {
    input
        .events
        .iter()
        .filter(|e| {
            matches!(
                e,
                InputEvent::MagnifyGesture { .. } | InputEvent::PanGesture { .. }
            )
        })
        .collect()
}

#[test]
fn two_fingers_spreading_apart_magnify_and_pan_around_their_midpoint() {
    let mut input = Input::default();
    input.apply(touch(1, TouchPhase::Started, 0.0, 0.0));
    input.apply(touch(2, TouchPhase::Started, 100.0, 0.0));
    input.apply(touch(2, TouchPhase::Moved, 200.0, 0.0));
    assert_eq!(
        gestures(&input),
        [
            &InputEvent::MagnifyGesture {
                x: 100.0,
                y: 0.0,
                factor: 2.0
            },
            &InputEvent::PanGesture {
                x: 100.0,
                y: 0.0,
                dx: 50.0,
                dy: 0.0
            },
        ]
    );
}

#[test]
fn two_fingers_moving_together_pan_by_their_midpoint() {
    let mut input = Input::default();
    input.apply(touch(1, TouchPhase::Started, 0.0, 0.0));
    input.apply(touch(2, TouchPhase::Started, 100.0, 0.0));
    input.apply(touch(1, TouchPhase::Moved, 0.0, 20.0));
    input.apply(touch(2, TouchPhase::Moved, 100.0, 20.0));
    let pans: Vec<_> = gestures(&input)
        .into_iter()
        .filter(|e| matches!(e, InputEvent::PanGesture { .. }))
        .collect();
    assert_eq!(pans.len(), 2);
    assert!(matches!(pans[1], InputEvent::PanGesture { dy, .. } if *dy == 10.0));
}

#[test]
fn one_finger_or_three_fingers_make_no_gesture() {
    let mut input = Input::default();
    input.apply(touch(1, TouchPhase::Started, 0.0, 0.0));
    input.apply(touch(1, TouchPhase::Moved, 50.0, 0.0));
    input.apply(touch(2, TouchPhase::Started, 100.0, 0.0));
    input.apply(touch(3, TouchPhase::Started, 100.0, 100.0));
    input.apply(touch(3, TouchPhase::Moved, 200.0, 200.0));
    assert!(gestures(&input).is_empty());
}

#[test]
fn a_trackpad_pinch_magnifies_at_the_cursor() {
    let mut input = Input::default();
    input.apply(InputEvent::PointerMoved { x: 10.0, y: 20.0 });
    let pinch = |delta| WindowEvent::PinchGesture {
        device_id: DeviceId::dummy(),
        delta,
        phase: TouchPhase::Moved,
    };
    input.handle_event(&pinch(0.25));
    input.handle_event(&pinch(f64::NAN));
    assert_eq!(
        gestures(&input),
        [&InputEvent::MagnifyGesture {
            x: 10.0,
            y: 20.0,
            factor: 1.25
        }]
    );
}

#[test]
fn files_dropped_together_arrive_as_one_event() {
    let mut input = Input::default();
    input.handle_event(&WindowEvent::DroppedFile(PathBuf::from("/tmp/a.png")));
    input.handle_event(&WindowEvent::DroppedFile(PathBuf::from("/tmp/b.txt")));
    assert_eq!(
        input.events,
        [InputEvent::FilesDropped {
            paths: vec!["/tmp/a.png".into(), "/tmp/b.txt".into()]
        }]
    );
    input.end_frame();
    input.handle_event(&WindowEvent::DroppedFile(PathBuf::from("/tmp/c")));
    assert_eq!(
        input.events,
        [InputEvent::FilesDropped {
            paths: vec!["/tmp/c".into()]
        }]
    );
}

#[test]
fn touch_events_from_winit_still_feed_the_gesture_recogniser() {
    let mut input = Input::default();
    let t = |id, phase, x| {
        WindowEvent::Touch(Touch {
            device_id: DeviceId::dummy(),
            phase,
            location: PhysicalPosition::new(x, 0.0),
            force: None,
            id,
        })
    };
    input.handle_event(&t(1, TouchPhase::Started, 0.0));
    input.handle_event(&t(2, TouchPhase::Started, 100.0));
    input.handle_event(&t(2, TouchPhase::Moved, 50.0));
    assert!(matches!(
        gestures(&input)[0],
        InputEvent::MagnifyGesture { factor, .. } if *factor == 0.5
    ));
}

#[test]
fn gestures_drops_and_delete_surrounding_read_from_json() {
    let events: Vec<InputEvent> = serde_json::from_value(json!([
        { "type": "magnify_gesture", "x": 1.0, "y": 2.0, "factor": 1.5 },
        { "type": "pan_gesture", "x": 1.0, "y": 2.0, "dx": 3.0, "dy": -4.0 },
        { "type": "files_dropped", "paths": ["notes.txt"] },
        { "type": "ime", "ime": "delete_surrounding", "before_bytes": 3, "after_bytes": 1 }
    ]))
    .unwrap();
    assert_eq!(
        events[3],
        InputEvent::Ime(Ime::DeleteSurrounding {
            before_bytes: 3,
            after_bytes: 1
        })
    );
    let mut input = Input::default();
    for e in events {
        input.apply(e);
    }
    assert_eq!(
        input.events.len(),
        4,
        "explicit gestures pass through as they are"
    );
}
