//! Opens a window and logs keyboard, mouse and frame timing. Escape closes it.

use luna_platform::log::info;
use luna_platform::{KeyCode, MouseButton, Platform, PlatformApp};

struct Demo;

impl PlatformApp for Demo {
    fn init(&mut self, platform: &mut Platform) {
        info!(
            "window {:?} open, {} worker threads",
            platform.window().inner_size(),
            luna_platform::thread_count()
        );
    }

    fn frame(&mut self, platform: &mut Platform) {
        let input = platform.input();
        for key in [
            KeyCode::KeyW,
            KeyCode::KeyA,
            KeyCode::KeyS,
            KeyCode::KeyD,
            KeyCode::Space,
        ] {
            if input.keys.just_pressed(key) {
                info!("pressed {key:?}");
            }
            if input.keys.just_released(key) {
                info!("released {key:?}");
            }
        }
        if input.mouse_buttons.just_pressed(MouseButton::Left) {
            info!("click at {:?}", input.cursor);
        }
        if input.wheel != (0.0, 0.0) {
            info!("wheel {:?}", input.wheel);
        }
        let time = platform.time();
        if time.frame.is_multiple_of(300) {
            info!(
                "frame {} elapsed {:.1}s delta {:.2}ms",
                time.frame,
                time.elapsed.as_secs_f32(),
                time.delta_secs() * 1000.0
            );
        }
        if input.keys.just_pressed(KeyCode::Escape) {
            platform.exit();
        }
    }
}

fn main() {
    if let Err(e) = luna_platform::run(Demo) {
        luna_platform::log::error!("{e}");
    }
}
