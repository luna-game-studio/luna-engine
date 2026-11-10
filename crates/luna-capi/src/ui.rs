//! UI (`luna.ui`): spawning widgets, editing the tree and reading laid-out rects.

use std::ffi::c_char;

use luna_ecs::{Entity, Registry};
use luna_ui::{UiGlobal, UiModule, UiRect};

use crate::*;

/// A node's rect as laid out by the last frame: `position` and `size` in the parent's space,
/// `xform` the root-space affine (x axis, y axis, origin).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LunaUiRect {
    pub position: [f32; 2],
    pub size: [f32; 2],
    pub xform: [f32; 6],
}

/// A live UI node, else `LUNA_ERR_NOT_FOUND`.
fn node(registry: &Registry, bits: u64) -> Res<Entity> {
    match Entity::from_bits(bits) {
        Some(e) if registry.get::<luna_ui::UiNode>(e).is_some() => Ok(e),
        _ => err(
            LUNA_ERR_NOT_FOUND,
            format!("entity {bits} is not a UI node"),
        ),
    }
}

/// Adds and enables the `luna.ui` module; enables it again if it was disabled.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_ui_add_module(app: *mut LunaApp) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        if app.module(luna_ui::UI).is_some() {
            return Ok(app.enable_module(luna_ui::UI)?);
        }
        Ok(app.add_module(UiModule::default())?)
    })
}

/// Spawns a widget of `kind` (`"control"`) last under `parent` (0 is the screen root) and
/// writes its entity to `out`. `props_json` (may be empty) sets initial component fields by
/// component short name, e.g. `{"UiPlace": {"offsets": [0, 0, 100, 30]}}`.
///
/// # Safety
/// `app` must be a live App; `kind` and `props_json` must point to `kind_len` and `len` bytes;
/// `out` must be a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_ui_spawn(
    app: *mut LunaApp,
    kind: *const c_char,
    kind_len: usize,
    parent: u64,
    props_json: *const c_char,
    len: usize,
    out: *mut u64,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        non_null(out, "out")?;
        let kind = text(kind, kind_len, "kind")?;
        let props = json_arg(props_json, len, "props_json")?;
        let w = &mut app.registry;
        let parent = match parent {
            0 => match luna_ui::screen_root(w) {
                Some(root) => root,
                None => return err(LUNA_ERR_FAILED, "there is no screen root"),
            },
            p => node(w, p)?,
        };
        let e = luna_ui::spawn(w, kind, Some(parent)).or_else(|e| err(LUNA_ERR_INVALID, e))?;
        if let Err(why) = luna_ui::set_props(w, e, &props) {
            w.despawn(e);
            return err(LUNA_ERR_INVALID, why);
        }
        put(out, e.to_bits(), "out")
    })
}

/// Moves `node` with its subtree under `parent`, before its child `before` (0 = last), as
/// `luna_entity_attach` does for UI nodes. `LUNA_ERR_INVALID` when `parent` is `node` or below
/// it, or `before` is not its child.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_ui_attach(
    app: *mut LunaApp,
    node: u64,
    parent: u64,
    before: u64,
) -> LunaStatus {
    guard(|| {
        let w = &mut self::app(app)?.registry;
        let (e, p) = (self::node(w, node)?, self::node(w, parent)?);
        let before = match before {
            0 => None,
            b => Some(self::node(w, b)?),
        };
        Ok(w.attach(e, p, before)?)
    })
}

/// Takes `node` with its subtree out of its parent, as `luna_entity_detach` does for UI nodes.
/// A node without parent is left as it is.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_ui_detach(app: *mut LunaApp, node: u64) -> LunaStatus {
    guard(|| {
        let w = &mut self::app(app)?.registry;
        let e = self::node(w, node)?;
        Ok(w.detach(e)?)
    })
}

/// Writes the node's rect as laid out by the last `luna_app_update`.
///
/// # Safety
/// `app` must be a live App and `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_ui_rect(
    app: *mut LunaApp,
    node: u64,
    out: *mut LunaUiRect,
) -> LunaStatus {
    guard(|| {
        let w = &self::app(app)?.registry;
        let e = self::node(w, node)?;
        let r = w.get::<UiRect>(e).copied().unwrap_or_default();
        let g = w.get::<UiGlobal>(e).copied().unwrap_or_default();
        let rect = LunaUiRect {
            position: r.position,
            size: r.size,
            xform: g.xform,
        };
        put(out, rect, "out")
    })
}
