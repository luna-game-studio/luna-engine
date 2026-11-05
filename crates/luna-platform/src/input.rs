use std::collections::HashSet;
use std::hash::Hash;

use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

/// Converts touchpad/pixel scrolling into the line units mouse wheels report.
const PIXELS_PER_LINE: f64 = 20.0;

/// Held / just pressed / just released state of one kind of button.
#[derive(Debug, Clone)]
pub struct Buttons<T> {
    pressed: HashSet<T>,
    just_pressed: HashSet<T>,
    just_released: HashSet<T>,
}

impl<T: Copy + Eq + Hash> Buttons<T> {
    pub fn pressed(&self, t: T) -> bool {
        self.pressed.contains(&t)
    }

    pub fn just_pressed(&self, t: T) -> bool {
        self.just_pressed.contains(&t)
    }

    pub fn just_released(&self, t: T) -> bool {
        self.just_released.contains(&t)
    }

    /// Every button currently held, in no particular order.
    pub fn iter_pressed(&self) -> impl Iterator<Item = T> + '_ {
        self.pressed.iter().copied()
    }

    pub fn press(&mut self, t: T) {
        if self.pressed.insert(t) {
            self.just_pressed.insert(t);
        }
    }

    pub fn release(&mut self, t: T) {
        if self.pressed.remove(&t) {
            self.just_released.insert(t);
        }
    }

    pub fn release_all(&mut self) {
        self.just_released.extend(self.pressed.drain());
    }

    pub fn end_frame(&mut self) {
        self.just_pressed.clear();
        self.just_released.clear();
    }
}

impl<T> Default for Buttons<T> {
    fn default() -> Self {
        Self {
            pressed: HashSet::new(),
            just_pressed: HashSet::new(),
            just_released: HashSet::new(),
        }
    }
}

/// Keyboard and mouse state for the current frame.
#[derive(Debug, Clone, Default)]
pub struct Input {
    pub keys: Buttons<KeyCode>,
    pub mouse_buttons: Buttons<MouseButton>,
    /// Physical pixels from the window's top-left corner; `None` while the cursor is outside.
    pub cursor: Option<(f32, f32)>,
    /// Scroll this frame in lines, `(x, y)`.
    pub wheel: (f32, f32),
}

impl Input {
    pub fn handle_event(&mut self, event: &WindowEvent) {
        match event {
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    match event.state {
                        ElementState::Pressed => self.keys.press(code),
                        ElementState::Released => self.keys.release(code),
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => match state {
                ElementState::Pressed => self.mouse_buttons.press(*button),
                ElementState::Released => self.mouse_buttons.release(*button),
            },
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = Some((position.x as f32, position.y as f32));
            }
            WindowEvent::CursorLeft { .. } => self.cursor = None,
            WindowEvent::MouseWheel { delta, .. } => {
                let (x, y) = match *delta {
                    MouseScrollDelta::LineDelta(x, y) => (x, y),
                    MouseScrollDelta::PixelDelta(p) => (
                        (p.x / PIXELS_PER_LINE) as f32,
                        (p.y / PIXELS_PER_LINE) as f32,
                    ),
                };
                self.wheel.0 += x;
                self.wheel.1 += y;
            }
            // Keys released while unfocused never reach us; drop them so nothing sticks.
            WindowEvent::Focused(false) => {
                self.keys.release_all();
                self.mouse_buttons.release_all();
            }
            _ => {}
        }
    }

    pub fn end_frame(&mut self) {
        self.keys.end_frame();
        self.mouse_buttons.end_frame();
        self.wheel = (0.0, 0.0);
    }
}
