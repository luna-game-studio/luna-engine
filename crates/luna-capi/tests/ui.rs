//! The `luna_ui_*` functions.

use std::ptr;

use luna_capi::*;

struct App(*mut LunaApp);

impl App {
    fn with_ui() -> Self {
        let mut app = ptr::null_mut();
        assert_eq!(unsafe { luna_app_create(&mut app) }, LUNA_OK);
        assert_eq!(unsafe { luna_ui_add_module(app) }, LUNA_OK);
        App(app)
    }

    fn spawn(&self, parent: u64, props: &str) -> Result<u64, LunaStatus> {
        let kind = "control";
        let mut e = 0;
        let status = unsafe {
            luna_ui_spawn(
                self.0,
                kind.as_ptr().cast(),
                kind.len(),
                parent,
                props.as_ptr().cast(),
                props.len(),
                &mut e,
            )
        };
        if status == LUNA_OK {
            Ok(e)
        } else {
            Err(status)
        }
    }

    fn rect(&self, e: u64) -> LunaUiRect {
        assert_eq!(unsafe { luna_app_update(self.0) }, LUNA_OK);
        let mut r = LunaUiRect::default();
        assert_eq!(unsafe { luna_ui_rect(self.0, e, &mut r) }, LUNA_OK);
        r
    }
}

impl Drop for App {
    fn drop(&mut self) {
        unsafe { luna_app_destroy(self.0) };
    }
}

#[test]
fn c_builds_a_ui_tree_and_reads_laid_out_rects() {
    let app = App::with_ui();
    let props = r#"{"UiPlace": {"offsets": [10, 20, 110, 70]}}"#;
    let panel = app.spawn(0, props).unwrap();
    let child = app
        .spawn(panel, r#"{"UiPlace": {"offsets": [5, 5, 15, 15]}}"#)
        .unwrap();
    let r = app.rect(child);
    assert_eq!((r.position, r.size), ([5.0, 5.0], [10.0, 10.0]));
    assert_eq!(r.xform, [1.0, 0.0, 0.0, 1.0, 15.0, 25.0]);

    let other = app.spawn(0, "").unwrap();
    assert_eq!(unsafe { luna_ui_attach(app.0, child, other, 0) }, LUNA_OK);
    assert_eq!(app.rect(child).xform[4..], [5.0, 5.0]);
    assert_eq!(
        unsafe { luna_ui_attach(app.0, other, child, 0) },
        LUNA_ERR_INVALID
    );
    assert_eq!(unsafe { luna_ui_detach(app.0, child) }, LUNA_OK);
    let sibling = app.spawn(other, "").unwrap();
    assert_eq!(
        unsafe { luna_ui_attach(app.0, child, other, sibling) },
        LUNA_OK
    );
}

#[test]
fn c_edits_ui_trees_with_the_core_hierarchy_and_despawns_subtrees() {
    let app = App::with_ui();
    let panel = app
        .spawn(0, r#"{"UiPlace": {"offsets": [10, 20, 110, 70]}}"#)
        .unwrap();
    let child = app
        .spawn(0, r#"{"UiPlace": {"offsets": [5, 5, 15, 15]}}"#)
        .unwrap();
    assert_eq!(app.rect(child).xform[4..], [5.0, 5.0]);
    assert_eq!(
        unsafe { luna_entity_attach(app.0, child, panel, 0) },
        LUNA_OK
    );
    assert_eq!(app.rect(child).xform[4..], [15.0, 25.0]);
    assert_eq!(unsafe { luna_entity_despawn(app.0, panel) }, LUNA_OK);
    let mut r = LunaUiRect::default();
    assert_eq!(
        unsafe { luna_ui_rect(app.0, child, &mut r) },
        LUNA_ERR_NOT_FOUND
    );
}

#[test]
fn unknown_kinds_and_entities_are_reported() {
    let app = App::with_ui();
    let mut e = 0;
    let kind = "nope";
    let status = unsafe {
        luna_ui_spawn(
            app.0,
            kind.as_ptr().cast(),
            kind.len(),
            0,
            ptr::null(),
            0,
            &mut e,
        )
    };
    assert_eq!(status, LUNA_ERR_INVALID);
    let mut r = LunaUiRect::default();
    assert_eq!(
        unsafe { luna_ui_rect(app.0, 99, &mut r) },
        LUNA_ERR_NOT_FOUND
    );
    assert_eq!(
        unsafe { luna_ui_detach(app.0, 1 << 40) },
        LUNA_ERR_NOT_FOUND
    );
}

fn symbol(app: &App, name: &str) -> u32 {
    let mut id = 0;
    let s = unsafe { luna_symbol_intern(app.0, name.as_ptr().cast(), name.len(), &mut id) };
    assert_eq!(s, LUNA_OK);
    id
}

fn component(app: &App, name: &str) -> u32 {
    let mut id = 0;
    let s = unsafe { luna_component_id(app.0, name.as_ptr().cast(), name.len(), &mut id) };
    assert_eq!(s, LUNA_OK, "{name}");
    id
}

#[test]
fn c_defines_a_ui_kind_as_data_and_spawns_a_node_of_it() {
    let app = App::with_ui();
    let kind = symbol(&app, "game.badge");
    let (def_id, kind_id) = (
        component(&app, "luna-ui::UiKindDef"),
        component(&app, "luna-ui::UiKind"),
    );
    let mut def = 0;
    let bytes = kind.to_ne_bytes();
    let s = unsafe { luna_entity_spawn(app.0, &def_id, 1, bytes.as_ptr(), 4, &mut def) };
    assert_eq!(s, LUNA_OK);
    let place = r#"{"min_size": [40, 20], "max_size": [-1, -1], "stretch_ratio": 1, "grow": [1, 1], "size_flags": [1, 1]}"#;
    let place_id = component(&app, "luna-ui::UiPlace");
    let s =
        unsafe { luna_entity_set_json(app.0, def, place_id, place.as_ptr().cast(), place.len()) };
    assert_eq!(s, LUNA_OK);

    let panel = app.spawn(0, "").unwrap();
    let mut badge = 0;
    let s = unsafe { luna_entity_spawn(app.0, &kind_id, 1, bytes.as_ptr(), 4, &mut badge) };
    assert_eq!(s, LUNA_OK);
    assert_eq!(
        unsafe { luna_entity_attach(app.0, badge, panel, 0) },
        LUNA_OK
    );
    assert_eq!(app.rect(badge).size, [40.0, 20.0]);
}
