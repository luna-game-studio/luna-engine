//! An example hot module adding a UI widget kind as data. `badge.define` defines the kind
//! `game.badge` by spawning a `luna-ui::UiKindDef` entity whose other components are the
//! kind's defaults: a node at least 40 × 20 that ignores the mouse and is themed as a `Label`.
//! `badge.spawn` spawns a node of that kind by giving a new entity only `luna-ui::UiKind`;
//! `luna.ui` completes it from the definition in its next layout.
//!
//! The component layouts below mirror `luna-ui`'s (`repr(C)`, fields in declaration order).
//!
//! Builds as a native `cdylib` (and an `rlib`).

use luna_abi::{Capability, Host, HotModule, status};

#[repr(C)]
#[derive(Clone, Copy)]
struct UiKindDef {
    name: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct UiKind {
    kind: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct UiMouse {
    filter: u8,
    force_pass_scroll: u8,
    behavior_recursive: u8,
    cursor: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct UiStyle {
    theme: u64,
    type_name: u32,
    variation: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct UiPlace {
    anchors: [f32; 4],
    offsets: [f32; 4],
    min_size: [f32; 2],
    max_size: [f32; 2],
    stretch_ratio: f32,
    grow: [u8; 2],
    size_flags: [u8; 2],
    propagate_max: u8,
    layout_dir: u8,
}

const KIND: &str = "game.badge";
const MOUSE_IGNORE: u8 = 2;
const DEFINE: u32 = 0;
const SPAWN: u32 = 1;

fn part<T: Copy>(host: Host, name: &str, v: &T) -> Result<(u32, Vec<u8>), i32> {
    // SAFETY: the mirrored components are plain `repr(C)` data.
    Ok((
        host.component_id(name)?,
        unsafe { luna_abi::bytes_of(v) }.to_vec(),
    ))
}

fn spawn(host: Host, parts: &[(u32, Vec<u8>)]) -> Result<(), i32> {
    let parts: Vec<(u32, &[u8])> = parts.iter().map(|(id, b)| (*id, &b[..])).collect();
    host.spawn(&parts)
}

struct BadgeModule;

impl HotModule for BadgeModule {
    fn load(host: Host) -> Result<(), i32> {
        let define = Capability {
            id: "badge.define",
            title: "Define the badge kind",
            summary: "Spawns the `game.badge` kind definition.",
            description: "Spawns a `luna-ui::UiKindDef` entity named `game.badge` whose other components are the kind's defaults: at least 40 × 20, ignoring the mouse, themed as a Label. Needs `registry_write = [\"luna.ui\"]`.",
            keywords: &["ui", "kind", "widget", "define"],
            effects: "mutating",
            idempotent: false,
            input_schema: r#"{"type":"object"}"#,
            output_schema: Some(r#"{"type":"object"}"#),
            examples: &[("{}", "define the kind")],
        };
        host.register_capability(&define.to_json(), DEFINE)?;
        let spawn = Capability {
            id: "badge.spawn",
            title: "Spawn a badge",
            summary: "Spawns an entity holding only `luna-ui::UiKind` of `game.badge`.",
            description: "`luna.ui` makes it a badge node in its next layout.",
            keywords: &["ui", "kind", "widget", "spawn"],
            effects: "mutating",
            idempotent: false,
            input_schema: r#"{"type":"object"}"#,
            output_schema: Some(r#"{"type":"object"}"#),
            examples: &[("{}", "spawn a badge")],
        };
        host.register_capability(&spawn.to_json(), SPAWN)
    }

    fn run_chunk(_: u32, _: luna_abi::Chunk<'_>) -> Result<(), i32> {
        Err(status::NOT_FOUND)
    }

    fn invoke(capability: u32, host: Host, _: &str) -> Result<(), i32> {
        let name = host.intern(KIND)?;
        match capability {
            DEFINE => {
                let place = UiPlace {
                    anchors: [0.0; 4],
                    offsets: [0.0; 4],
                    min_size: [40.0, 20.0],
                    max_size: [-1.0; 2],
                    stretch_ratio: 1.0,
                    grow: [1; 2],
                    size_flags: [1; 2],
                    propagate_max: 0,
                    layout_dir: 0,
                };
                let mouse = UiMouse {
                    filter: MOUSE_IGNORE,
                    force_pass_scroll: 1,
                    behavior_recursive: 0,
                    cursor: 0,
                };
                let style = UiStyle {
                    theme: 0,
                    type_name: host.intern("Label")?,
                    variation: 0,
                };
                spawn(
                    host,
                    &[
                        part(host, "luna-ui::UiKindDef", &UiKindDef { name })?,
                        part(host, "luna-ui::UiPlace", &place)?,
                        part(host, "luna-ui::UiMouse", &mouse)?,
                        part(host, "luna-ui::UiStyle", &style)?,
                    ],
                )?;
            }
            SPAWN => spawn(
                host,
                &[part(host, "luna-ui::UiKind", &UiKind { kind: name })?],
            )?,
            _ => return Err(status::NOT_FOUND),
        }
        host.set_result("{}")
    }
}

luna_abi::luna_module!(BadgeModule, manifest = "module.toml");
