use luna_app::{
    App, CapError, CapabilityDesc, Effects, Example, Module, ModuleContext, ModuleError,
    ModuleManifest,
};
use luna_platform::{Input, Time};
use serde_json::{Value, json};

use crate::{AppExit, MainWindow};

/// Exposes the platform layer (window, frame timing, input, exit) as agent capabilities.
pub struct PlatformModule;

fn no_args() -> Value {
    json!({ "type": "object", "properties": {} })
}

fn info(app: &mut App, _: Value) -> Result<Value, CapError> {
    let w = &app.world;
    let time = w.resource::<Time>();
    let window = w.resource::<MainWindow>().map(|MainWindow(win)| {
        let size = win.inner_size();
        json!({ "width": size.width, "height": size.height, "scale_factor": win.scale_factor() })
    });
    Ok(json!({
        "frame": time.map_or(0, |t| t.frame),
        "delta_ms": time.map_or(0.0, |t| t.delta.as_secs_f64() * 1000.0),
        "elapsed_s": time.map_or(0.0, |t| t.elapsed.as_secs_f64()),
        "window": window,
    }))
}

fn input(app: &mut App, _: Value) -> Result<Value, CapError> {
    let default = Input::default();
    let input = app.world.resource::<Input>().unwrap_or(&default);
    let mut keys: Vec<String> = input
        .keys
        .iter_pressed()
        .map(|k| format!("{k:?}"))
        .collect();
    keys.sort();
    let mut buttons: Vec<String> = input
        .mouse_buttons
        .iter_pressed()
        .map(|b| format!("{b:?}"))
        .collect();
    buttons.sort();
    Ok(json!({
        "keys": keys,
        "mouse_buttons": buttons,
        "cursor": input.cursor.map(|(x, y)| json!([x, y])),
        "wheel": [input.wheel.0, input.wheel.1],
    }))
}

impl Module for PlatformModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("luna.platform", env!("CARGO_PKG_VERSION"), &[])
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.capability(
            CapabilityDesc {
                title: "Platform info".into(),
                summary: "Frame counter, last frame time and the main window's size.".into(),
                description: "`window` is null when the App runs headless (no platform loop)."
                    .into(),
                keywords: vec![
                    "window".into(),
                    "frame time".into(),
                    "fps".into(),
                    "resolution".into(),
                ],
                input_schema: no_args(),
                idempotent: true,
                examples: vec![Example::new(json!({}), "read frame timing")],
                ..CapabilityDesc::new("platform.info", Effects::ReadOnly)
            },
            info,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Input state".into(),
                summary: "Keys and mouse buttons held this frame, cursor position and wheel."
                    .into(),
                description:
                    "Key names are physical key codes such as `KeyW`, `Space`, `ArrowLeft`.".into(),
                keywords: vec![
                    "keyboard".into(),
                    "mouse".into(),
                    "input".into(),
                    "cursor".into(),
                ],
                input_schema: no_args(),
                idempotent: true,
                examples: vec![Example::new(json!({}), "see what the player is pressing")],
                ..CapabilityDesc::new("platform.input", Effects::ReadOnly)
            },
            input,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Exit".into(),
                summary: "Stops the platform loop after the current frame.".into(),
                keywords: vec!["quit".into(), "close".into(), "shutdown".into()],
                input_schema: no_args(),
                idempotent: true,
                examples: vec![Example::new(json!({}), "close the game")],
                ..CapabilityDesc::new("platform.exit", Effects::Destructive)
            },
            |app, _| {
                app.world.insert_resource(AppExit);
                Ok(json!({ "exiting": true }))
            },
        )?;
        Ok(())
    }
}
