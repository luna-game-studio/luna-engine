//! A popup as a native OS window, end to end on a desktop: opens a forced-native popup holding a
//! button over the main window, clicks the button through the platform's input queue as the
//! popup's OS window, checks that the press reached the button and gave it the focus, then
//! presses in the main window and checks that the popup and its OS window closed. Exits with 0
//! when every step passed, 1 otherwise (after at most 600 frames).
//!
//!     cargo run -p luna --example native_popup [--features vulkan]

use std::process::ExitCode;
use std::sync::atomic::{AtomicU8, Ordering};

use luna::luna_platform::{InputEvent, MouseButton, Services};
use luna::luna_platform_module::{NativeWindow, PLATFORM, Window};
use luna::luna_renderer::{RendererConfig, RendererModule};
use luna::luna_ui::{self as ui, UiModule, UiWindow, events};
use luna::{App, Entity, Module, ModuleContext, ModuleError, ModuleManifest, Stage, World};

/// 0 running, 1 passed, 2 failed.
static RESULT: AtomicU8 = AtomicU8::new(0);

#[derive(Default)]
struct Check {
    frame: u32,
    step: u8,
    popup: Option<Entity>,
    button: Option<Entity>,
    cursor: Option<luna::luna_ecs::EventCursor>,
    pressed: bool,
}

fn click(services: &Services, window: u64, x: f32, y: f32) {
    services.queue_input(InputEvent::Window { window });
    services.queue_input(InputEvent::PointerMoved { x, y });
    for pressed in [true, false] {
        let button = MouseButton::Left;
        services.queue_input(InputEvent::MouseButton { button, pressed });
    }
}

impl Check {
    fn run(&mut self, world: &mut World) {
        self.frame += 1;
        let services = luna::luna_platform_module::services(world).unwrap();
        let cursor = self.cursor.get_or_insert_with(|| events::cursor(world));
        for (ev, _) in events::read(world, cursor).unwrap_or_default() {
            let kind = world.symbol_name(luna::luna_ecs::Symbol(ev.kind));
            if kind == Some("pressed") && ev.source == self.button {
                self.pressed = true;
            }
        }
        match self.step {
            // The platform says whether it opens native windows once the first frame ran.
            0 if self.frame > 2 => {
                let platform = world.find_singleton(PLATFORM).unwrap();
                let tagged = world
                    .get::<luna::luna_platform_module::NativeWindows>(platform)
                    .is_some();
                println!("native windows supported: {tagged}");
                let p = ui::spawn(world, "popup_panel", None).unwrap();
                world.get_mut::<UiWindow>(p).unwrap().force_native = true;
                let b = ui::spawn(world, "button", Some(p)).unwrap();
                ui::set_size(world, b, [120.0, 40.0], false).unwrap();
                ui::popup(world, p, [200.0, 150.0, 160.0, 80.0]).unwrap();
                (self.popup, self.button) = (Some(p), Some(b));
                self.step = 1;
            }
            1 => {
                let p = self.popup.unwrap();
                let open = services.native_window(p.to_bits()).is_some();
                if let (true, Some(w)) = (open, world.get::<Window>(p).copied()) {
                    let n = world.get::<NativeWindow>(p).unwrap();
                    println!(
                        "popup opened as an OS window: {} x {} logical at scale {} (asked {:?})",
                        w.width, w.height, w.scale, n.size
                    );
                    self.step = 2;
                    self.frame = 0;
                }
            }
            // A few frames for the window to show what it draws.
            2 if self.frame > 30 => {
                let (p, b) = (self.popup.unwrap(), self.button.unwrap());
                let Some(scale) = world.get::<Window>(p).map(|w| w.scale) else {
                    let s = world.get::<ui::UiWindowState>(p).copied();
                    println!("the popup closed before the click: {s:?}");
                    return self.finish(world, false);
                };
                let r = *world.get::<ui::UiRect>(b).unwrap();
                let g = *world.get::<ui::UiGlobal>(b).unwrap();
                let at = world.get::<UiWindow>(p).unwrap().position;
                let local = [g.xform[4] - at[0], g.xform[5] - at[1]];
                let (x, y) = (
                    (local[0] + r.size[0] / 2.0) * scale,
                    (local[1] + r.size[1] / 2.0) * scale,
                );
                click(&services, p.to_bits(), x, y);
                self.step = 3;
                self.frame = 0;
            }
            3 if self.frame > 5 => {
                let (p, b) = (self.popup.unwrap(), self.button.unwrap());
                let focused = ui::focused_window(world) == Some(p);
                let owner = ui::focus_owner(world, p) == Some(b);
                println!(
                    "button pressed: {}, popup holds the window focus: {focused}, button the focus: {owner}",
                    self.pressed
                );
                if !(self.pressed && focused && owner) {
                    return self.finish(world, false);
                }
                click(&services, 0, 5.0, 5.0);
                self.step = 4;
                self.frame = 0;
            }
            4 if self.frame > 5 => {
                let p = self.popup.unwrap();
                let shown = world.get::<ui::UiCanvas>(p).is_some_and(|c| c.visible);
                let open = services.native_window(p.to_bits()).is_some();
                println!("after a press in the main window: shown {shown}, OS window open {open}");
                self.finish(world, !shown && !open);
            }
            _ if self.frame > 600 => {
                println!("timed out at step {}", self.step);
                self.finish(world, false);
            }
            _ => {}
        }
    }

    fn finish(&mut self, world: &mut World, ok: bool) {
        RESULT.store(if ok { 1 } else { 2 }, Ordering::SeqCst);
        luna::luna_platform_module::request_exit(world);
        self.step = u8::MAX;
    }
}

struct CheckModule;

impl Module for CheckModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("example.native_popup", "0.1.0")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let mut check = Check::default();
        ctx.add_system(Stage::Update, "example.native_popup.check", move |w| {
            check.run(w)
        });
        Ok(())
    }
}

fn main() -> ExitCode {
    let mut app = App::new();
    app.add_module(luna::PlatformModule).unwrap();
    app.add_module(RendererModule::new(RendererConfig::default()))
        .unwrap();
    app.add_module(UiModule::default()).unwrap();
    app.add_module(CheckModule).unwrap();
    if let Err(e) = luna::run(app) {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }
    match RESULT.load(Ordering::SeqCst) {
        1 => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}
