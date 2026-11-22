//! The editor's native script, its UI actions and replay through the App's invoke boundary.

use std::path::{Path, PathBuf};

use luna::luna_ecs::{Entity, Symbol, component};
use luna::luna_scene::{Name, Transform};
use luna::{App, Project, luna_script, luna_ui};
use serde_json::{Value, json};

const EDITOR_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../luna-editor");
const EDITOR: &str = "luna.editor";
const PANEL: &str = "luna.editor.selection";
const NEXT: &str = "luna.editor.next";
const POPOUT: &str = "luna.editor.pop_out";
const SCENE: &str = r#"# Keep this comment.
[scene]
id = "4nqfxpn5nv"

[[entity]]
name = "crate"
Transform = { translation = [1, 0, 0], scale = [1.0, 1.0, 1.0] } # Keep this too.
"#;
const PROJECT: &str = r#"
[project]
name = "Editor fixture"
main_scene = "@main.scene#4nqfxpn5nv"
modules = ["luna.platform", "luna.ui", "luna.script"]

[singleton."luna.script"]
ScriptSettings = { eval = 1 }
"#;

fn fixture(name: &str) -> (App, PathBuf) {
    fixture_with(name, &[])
}

fn fixture_with(name: &str, files: &[(&str, &str)]) -> (App, PathBuf) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("editor-{name}"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("luna.project"), PROJECT).unwrap();
    let scene = root.join("main.scene");
    std::fs::write(&scene, SCENE).unwrap();
    for (path, text) in files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let mut app = Project::open(root.join("luna.project"))
        .unwrap()
        .app(&[])
        .unwrap();
    luna_ui::set_screen_size(&mut app.registry, [800.0, 600.0], 1.0);
    (app, scene)
}

fn load_editor(app: &mut App) {
    let manifest = Path::new(EDITOR_DIR).join("luna.module");
    assert_eq!(luna_script::load(app, manifest).unwrap(), EDITOR);
    assert!(app.module(EDITOR).unwrap().manifest.tooling);
}

fn named(app: &App, name: &str) -> Option<Entity> {
    let symbol = app.registry.symbol(name)?;
    let id = app.registry.component_id::<Name>().unwrap();
    app.registry.entities_with(vec![id]).unwrap().find(|&e| {
        app.registry
            .get::<Name>(e)
            .is_some_and(|n| Symbol(n.name) == symbol)
    })
}

fn eval(app: &mut App, code: &str, args: Value) -> Value {
    app.invoke("script.eval", json!({ "code": code, "args": args }))
        .unwrap_or_else(|e| panic!("{e}\n{code}"))["value"]
        .clone()
}

#[test]
fn script_eval_reads_the_symbols_of_a_file_backed_asset() {
    let (mut app, _) = fixture_with(
        "asset-symbols",
        &[("other.scene", "[scene]\nid = \"6jcsb9g1a3\"\n")],
    );
    let asset = luna::luna_scene::load_path(&mut app.registry, "other.scene").unwrap();
    assert_eq!(
        app.registry
            .get::<luna::luna_scene::Asset>(asset)
            .unwrap()
            .importer,
        u32::MAX
    );
    assert_eq!(
        eval(
            &mut app,
            r#"
            import { Asset } from "luna.assets";
            const { kind, importer } = luna.registry.get(args, Asset);
            return [kind, importer];
            "#,
            json!(asset.to_bits()),
        ),
        json!(["scene", ""]),
    );
}

fn selection(app: &mut App) -> u64 {
    eval(
        app,
        r#"
        const Selection = luna.registry.handle("luna-editor::Selection");
        return luna.registry.get(args, Selection).entity;
        "#,
        json!(named(app, PANEL).unwrap().to_bits()),
    )
    .as_u64()
    .unwrap()
}

fn press(app: &mut App, name: &str) {
    press_node(app, named(app, name).unwrap());
}

fn press_node(app: &mut App, node: Entity) {
    eval(
        app,
        r#"luna.api("luna.ui.api.v1").button_press({ node: args });"#,
        json!(node.to_bits()),
    );
}

fn actions(app: &mut App) -> Vec<Value> {
    let mut all = Vec::new();
    loop {
        let page = app
            .invoke(
                "editor.actions",
                json!({ "offset": all.len(), "limit": 64 }),
            )
            .unwrap();
        all.extend(page["actions"].as_array().unwrap().iter().cloned());
        if page["next"].is_null() {
            return all;
        }
    }
}

fn invoke_at_boundary(app: &mut App, id: &str, args: Value) -> Result<Value, luna_app::CapError> {
    use luna::luna_ecs::Component;
    use luna_app::{InvokeResult, invoke_async, invoke_result};
    let channel = app.registry.channel_id(InvokeResult::NAME).unwrap();
    let mut cursor = app.registry.channel_cursor(channel);
    let ticket = invoke_async(&mut app.registry, id, args).unwrap();
    platform_frame(app);
    app.registry
        .read_events(&mut cursor)
        .unwrap()
        .map(|event| invoke_result(&event))
        .find_map(|(tag, result)| (tag == ticket).then_some(result))
        .unwrap()
}

fn platform_frame(app: &mut App) {
    luna::step(
        app,
        luna::PlatformFrame {
            events: vec![],
            time: luna::Time::new(luna::luna_platform::Instant::now()),
        },
    );
}

fn click(app: &mut App, name: &str) {
    let node = named(app, name).unwrap_or_else(|| panic!("missing control {name}"));
    app.invoke("ui.input.click", json!({ "entity": node.to_bits() }))
        .unwrap();
}

fn text(app: &mut App, name: &str) -> String {
    let node = named(app, name).unwrap_or_else(|| panic!("missing control {name}"));
    luna_ui::text::text(&mut app.registry, node)
}

const TRANSLATION: &str = "luna.editor.field.luna-scene::Transform.translation";
const SCALE: &str = "luna.editor.field.luna-scene::Transform.scale";
const ROTATION: &str = "luna.editor.field.luna-scene::Transform.rotation";

fn inspect_crate(app: &mut App) -> Entity {
    let target = named(app, "crate").unwrap();
    load_editor(app);
    platform_frame(app);
    platform_frame(app);
    click(app, &format!("luna.editor.entity.{}", target.to_bits()));
    platform_frame(app);
    platform_frame(app);
    target
}

const NOTE_TEXT: &str = "luna.editor.note_text";
const NOTE_REGION: &str = "luna.editor.note_region";
const READ_NOTES: &str = r#"
    import { fromUtf8 } from "luna";
    import { Name } from "luna.scene";
    const r = luna.registry;
    const Note = r.handle("luna-editor::Note");
    const entries = args ? r.children(args) : r.query(Note);
    return entries.map(e => ({
        id: r.get(e, Name).name,
        state: r.get(e, Note).state,
        text: fromUtf8(r.blob(e, "luna-editor::note_text")),
        ...JSON.parse(fromUtf8(r.blob(e, "luna-editor::note_context"))),
    })).sort((a, b) => a.id < b.id ? -1 : a.id === b.id ? 0 : 1);
"#;
const RESOLVE_NOTE: &str = r#"
    import { Name } from "luna.scene";
    const r = luna.registry;
    const Note = r.handle("luna-editor::Note");
    const path = "notes.scene";
    const { hash } = luna.invoke("asset.get", { path });
    const { root } = luna.invoke("scene.load", { path });
    try {
        const note = r.children(root).find(e => r.get(e, Note) && r.get(e, Name)?.name === args);
        if (!note) throw new Error("No note " + args);
        r.set(note, Note, { state: "resolved" });
        return luna.invoke("scene.save", { root, path, expected_hash: hash });
    } finally {
        r.despawn(root);
    }
"#;

#[test]
fn a_note_from_the_inspector_keeps_its_context_after_restart() {
    let (mut app, scene) = rendered_fixture("note-inspector");
    luna_ui::set_screen_size(&mut app.registry, [1280.0, 720.0], 1.0);
    let crate_entity = inspect_crate(&mut app);
    assert_eq!(selection(&mut app), crate_entity.to_bits());
    let camera = named(&app, "camera").unwrap();
    eval(
        &mut app,
        r#"
        import { Transform } from "luna.scene";
        luna.registry.set(args, Transform, { translation: [3.25, 0, 0] });
        "#,
        json!(crate_entity.to_bits()),
    );
    submit(&mut app, NOTE_TEXT, "这个箱子浮在空中");
    let notes = eval(&mut app, READ_NOTES, Value::Null);
    let note = &notes[0];
    assert_eq!(note["state"], "open");
    assert_eq!(note["text"], "这个箱子浮在空中");
    let subject = &note["entities"][0];
    assert_eq!(subject["entity"], crate_entity.to_bits());
    assert_eq!(subject["name"], "crate");
    assert_eq!(
        subject["source"],
        json!({ "path": "main.scene", "line": 10, "column": 1 })
    );
    assert_eq!(
        subject["components"]["luna-scene::Transform"]["translation"],
        json!([3.25, 0, 0])
    );
    assert_eq!(std::fs::read_to_string(&scene).unwrap(), VIEW_SCENE);
    assert_eq!(note["camera"]["entity"], camera.to_bits());
    assert_eq!(
        note["camera"]["components"]["luna-renderer::Camera"]["active"],
        1
    );
    let png = note["screenshot"]["path"].as_str().unwrap();
    assert_eq!(png, format!("notes/{}.png", note["id"].as_str().unwrap()));
    let screenshot = std::fs::read(scene.with_file_name(png)).unwrap();
    assert!(screenshot.starts_with(b"\x89PNG\r\n\x1a\n"));
    let dimension = |i| u32::from_be_bytes(screenshot[i..i + 4].try_into().unwrap());
    assert_eq!(
        dimension(16),
        note["screenshot"]["width"].as_u64().unwrap() as u32
    );
    assert_eq!(
        dimension(20),
        note["screenshot"]["height"].as_u64().unwrap() as u32
    );
    assert!(dimension(16) < 1280);
    assert!(dimension(20) < 720);
    drop(app);

    let mut restarted = Project::open(scene.with_file_name("luna.project"))
        .unwrap()
        .app(&[])
        .unwrap();
    let saved = eval(
        &mut restarted,
        r#"
        const { data } = luna.invoke("asset.get", { path: "notes.scene" });
        return data.entity.map(e => ({
            id: e.name, state: e.Note.state, text: e.note_text, ...JSON.parse(e.note_context),
        }));
        "#,
        Value::Null,
    );
    assert_eq!(saved, notes);
    let raw = eval(
        &mut restarted,
        "return luna.invoke('asset.get', { path: args, raw: true });",
        json!(png),
    );
    assert_eq!(raw["bytes"], screenshot.len());
    assert!(
        raw["data"]["base64"]
            .as_str()
            .unwrap()
            .starts_with("iVBORw0KGgo")
    );
    restarted
        .invoke(
            "script.load",
            json!({ "path": Path::new(EDITOR_DIR).join("luna.module") }),
        )
        .unwrap();
    restarted
        .invoke("module.disable", json!({ "name": EDITOR }))
        .unwrap();
    let root = eval(
        &mut restarted,
        "return luna.invoke('scene.load', { path: 'notes.scene' }).root;",
        Value::Null,
    );
    assert_eq!(eval(&mut restarted, READ_NOTES, root), notes);
    eval(&mut restarted, RESOLVE_NOTE, note["id"].clone());
    let root = eval(
        &mut restarted,
        "return luna.invoke('scene.load', { path: 'notes.scene' }).root;",
        Value::Null,
    );
    assert_eq!(
        eval(&mut restarted, READ_NOTES, root)[0]["state"],
        "resolved"
    );
    assert!(named(&restarted, PANEL).is_none());
}

#[test]
fn a_note_records_the_camera_that_drew_its_screenshot_and_reports_the_png_save() {
    let (mut app, _) = rendered_fixture("note-previous-camera");
    luna_ui::set_screen_size(&mut app.registry, [1280.0, 720.0], 1.0);
    let original = named(&app, "camera").unwrap().to_bits();
    let second = eval(
        &mut app,
        r#"
        import { Camera } from "luna.renderer";
        import { Transform } from "luna.scene";
        return luna.registry.spawn([[Camera, { active: 0 }], [Transform, { translation: [0, 0, 5] }]]);
        "#,
        Value::Null,
    );
    let old_lens = app
        .registry
        .get::<luna::luna_renderer::Camera>(Entity::from_bits(original).unwrap())
        .unwrap()
        .fov_y;
    inspect_crate(&mut app);
    luna_app::invoke_async(
        &mut app.registry,
        "script.eval",
        json!({
            "code": r#"
                import { Camera } from "luna.renderer";
                luna.registry.set(args[0], Camera, { active: 0, fov_y: 0.5 });
                luna.registry.set(args[1], Camera, { active: 1 });
            "#,
            "args": [original, second],
        }),
    )
    .unwrap();
    submit(&mut app, NOTE_TEXT, "A note on the camera's frame");
    let notes = eval(&mut app, READ_NOTES, Value::Null);
    let note = &notes[0];
    assert_eq!(note["camera"]["entity"], original);
    assert_eq!(note["camera"]["pose"]["translation"], json!([0, 0, 5]));
    assert_eq!(
        note["camera"]["components"]["luna-renderer::Camera"]["fov_y"].as_f64(),
        Some(f64::from(old_lens))
    );
    let authors = eval(
        &mut app,
        r#"
        import { fromUtf8 } from "luna";
        import { ProjectFileChanged } from "luna.core";
        const events = luna.registry.events(ProjectFileChanged);
        return Array.from({ length: events.len }, (_, i) => i)
            .filter(i => JSON.parse(fromUtf8(events.payload(i))).path === args)
            .map(i => events.author(i));
        "#,
        note["screenshot"]["path"].clone(),
    );
    assert_eq!(authors, json!([EDITOR]));
}

#[test]
fn notes_from_another_session_survive_a_new_capture_and_resolution() {
    let (mut first, scene) = rendered_fixture("shared-notes");
    luna_ui::set_screen_size(&mut first.registry, [1280.0, 720.0], 1.0);
    inspect_crate(&mut first);
    submit(&mut first, NOTE_TEXT, "First session");
    let original = eval(&mut first, READ_NOTES, Value::Null);
    let png = scene.with_file_name(original[0]["screenshot"]["path"].as_str().unwrap());
    let first_bytes = std::fs::read(&png).unwrap();

    let mut second = open_rendered_project(scene.with_file_name("luna.project"));
    luna_ui::set_screen_size(&mut second.registry, [1280.0, 720.0], 1.0);
    inspect_crate(&mut second);
    submit(&mut second, NOTE_TEXT, "Second session");
    let notes = eval(&mut second, READ_NOTES, Value::Null);
    assert_eq!(notes[0], original[0]);
    assert_eq!(notes[1]["text"], "Second session");
    let second_png = scene.with_file_name(notes[1]["screenshot"]["path"].as_str().unwrap());
    let second_bytes = std::fs::read(&second_png).unwrap();

    let occupied = scene.with_file_name("notes/note-3.png");
    std::fs::copy(&png, &occupied).unwrap();
    submit(&mut first, NOTE_TEXT, "First session again");
    let notes = eval(&mut first, READ_NOTES, Value::Null);
    assert_eq!(notes[0], original[0]);
    assert_eq!(notes[1]["text"], "Second session");
    assert_eq!(notes[2]["id"], "note-4");
    assert_eq!(notes[2]["text"], "First session again");

    eval(&mut second, RESOLVE_NOTE, notes[0]["id"].clone());
    let file = eval(
        &mut first,
        "return luna.invoke('asset.get', { path: 'notes.scene' }).data;",
        Value::Null,
    );
    assert_eq!(file["entity"][0]["Note"]["state"], "resolved");
    assert_eq!(file["entity"][2]["name"], "note-4");
    assert_eq!(std::fs::read(png).unwrap(), first_bytes);
    assert_eq!(std::fs::read(second_png).unwrap(), second_bytes);
    assert_eq!(std::fs::read(occupied).unwrap(), first_bytes);
}

#[test]
fn a_game_view_note_and_its_resolution_replay_the_registry_and_project_files() {
    let (mut app, scene) = rendered_fixture("note-region");
    let (mut replay, replay_scene) = rendered_fixture("note-region-replay");
    let subject = named(&app, "crate").unwrap();
    load_editor(&mut app);
    load_editor(&mut replay);
    replay.disable_module(EDITOR).unwrap();

    let mut replayed = 0;
    let start = luna::luna_platform::Instant::now();
    let mut time = luna::Time::new(start);
    let mut frame = 0;
    let mut replay_frame = |app: &mut App, replay: &mut App| {
        frame += 1;
        time.tick(start + std::time::Duration::from_millis(frame * 10));
        let run = |app: &mut App| {
            luna::step(
                app,
                luna::PlatformFrame {
                    events: vec![],
                    time,
                },
            );
        };
        run(app);
        let log = actions(app);
        for action in &log[replayed..] {
            luna::luna_app::invoke_async_from(
                &mut replay.registry,
                action["id"].as_str().unwrap(),
                action["args"].clone(),
                EDITOR,
            )
            .unwrap();
        }
        replayed = log.len();
        run(replay);
    };
    for _ in 0..3 {
        replay_frame(&mut app, &mut replay);
    }

    let input = |app: &mut App, x, y, buttons: &[bool]| {
        let mut events = vec![json!({ "type": "pointer_moved", "x": x, "y": y })];
        events.extend(buttons.iter().map(
            |pressed| json!({ "type": "mouse_button", "button": "Left", "pressed": pressed }),
        ));
        app.invoke("platform.input.simulate", json!({ "events": events }))
            .unwrap();
    };
    for app in [&mut app, &mut replay] {
        input(app, 1035, 360, &[true, false]);
    }
    for _ in 0..3 {
        replay_frame(&mut app, &mut replay);
    }
    assert_eq!(selection(&mut app), subject.to_bits());

    for app in [&mut app, &mut replay] {
        click(app, NOTE_REGION);
    }
    replay_frame(&mut app, &mut replay);
    for app in [&mut app, &mut replay] {
        input(app, 1160, 520, &[true]);
    }
    replay_frame(&mut app, &mut replay);
    for app in [&mut app, &mut replay] {
        input(app, 1017, 315, &[false]);
    }
    replay_frame(&mut app, &mut replay);
    for app in [&mut app, &mut replay] {
        queue_submit(
            app,
            NOTE_TEXT,
            "The crate covers the marker in this region.",
        );
    }
    for _ in 0..2 {
        replay_frame(&mut app, &mut replay);
    }
    let notes = eval(&mut app, READ_NOTES, Value::Null);
    assert_eq!(notes[0]["state"], "open");
    assert_eq!(notes[0]["entities"][0]["entity"], subject.to_bits());
    assert_eq!(
        notes[0]["region"],
        json!({ "x": 1017, "y": 315, "width": 143, "height": 205 })
    );
    assert_eq!(notes[0]["screenshot"]["width"], 143);
    assert_eq!(notes[0]["screenshot"]["height"], 205);
    assert_eq!(eval(&mut replay, READ_NOTES, Value::Null), notes);

    for app in [&mut app, &mut replay] {
        input(app, 1260, 650, &[true, false]);
    }
    for _ in 0..3 {
        replay_frame(&mut app, &mut replay);
    }
    assert_eq!(selection(&mut app), 0);
    for app in [&mut app, &mut replay] {
        click(app, NOTE_REGION);
    }
    replay_frame(&mut app, &mut replay);
    for app in [&mut app, &mut replay] {
        input(app, 1168, 600, &[true]);
    }
    replay_frame(&mut app, &mut replay);
    for app in [&mut app, &mut replay] {
        input(app, 1264, 680, &[false]);
        queue_submit(app, NOTE_TEXT, "The background is too bright here.");
    }
    for _ in 0..2 {
        replay_frame(&mut app, &mut replay);
    }
    let notes = eval(&mut app, READ_NOTES, Value::Null);
    assert_eq!(notes.as_array().unwrap().len(), 2);
    assert_eq!(notes[1]["entities"], json!([]));
    assert_eq!(eval(&mut replay, READ_NOTES, Value::Null), notes);

    let id = notes[0]["id"].as_str().unwrap();
    for app in [&mut app, &mut replay] {
        luna_ui::set_screen_size(&mut app.registry, [1280.0, 720.0], 1.0);
    }
    replay_frame(&mut app, &mut replay);
    for app in [&mut app, &mut replay] {
        let note = named(app, id).unwrap().to_bits();
        click(app, &format!("luna.editor.entity.{note}"));
    }
    for _ in 0..2 {
        replay_frame(&mut app, &mut replay);
    }
    let selected = named(&app, id).unwrap().to_bits();
    assert_eq!(selection(&mut app), selected);
    assert_eq!(
        text(&mut app, "luna.editor.field.luna-editor::Note.state"),
        "open"
    );
    for app in [&mut app, &mut replay] {
        queue_submit(app, "luna.editor.field.luna-editor::Note.state", "resolved");
    }
    replay_frame(&mut app, &mut replay);
    assert_eq!(
        eval(&mut app, READ_NOTES, Value::Null)[0]["state"],
        "resolved",
        "{}",
        text(&mut app, "luna.editor.status")
    );
    for app in [&mut app, &mut replay] {
        click(app, "luna.editor.save");
    }
    replay_frame(&mut app, &mut replay);
    for app in [&mut app, &mut replay] {
        let updated = eval(app, READ_NOTES, Value::Null);
        assert_eq!(updated[0]["state"], "resolved");
        assert_eq!(updated[1], notes[1]);
        let saved = eval(
            app,
            "return luna.invoke('asset.get', { path: 'notes.scene' }).data;",
            Value::Null,
        );
        assert_eq!(saved["entity"][0]["Note"]["state"], "resolved");
        click(app, "luna.editor.play");
    }
    replay_frame(&mut app, &mut replay);
    app.disable_module(EDITOR).unwrap();
    for app in [&mut app, &mut replay] {
        luna::step(
            app,
            luna::PlatformFrame {
                events: vec![],
                time,
            },
        );
    }
    assert!(
        app.registry.snapshot(false) == replay.registry.snapshot(false),
        "complete recorded and replayed Registry snapshots differ"
    );
    let pngs = notes
        .as_array()
        .unwrap()
        .iter()
        .map(|note| note["screenshot"]["path"].as_str().unwrap());
    for path in ["main.scene", "notes.scene"].into_iter().chain(pngs) {
        assert_eq!(
            std::fs::read(scene.with_file_name(path)).unwrap(),
            std::fs::read(replay_scene.with_file_name(path)).unwrap(),
            "{path}"
        );
    }
}

#[test]
fn undo_restores_explicit_defaults_and_absent_keys_as_written() {
    let (mut app, path) = fixture("undo-source");
    let target = inspect_crate(&mut app);
    submit(&mut app, SCALE, "2, 2, 2");
    submit(&mut app, ROTATION, "0, 1, 0, 0");
    click(&mut app, "luna.editor.save");
    platform_frame(&mut app);
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("scale = [2, 2, 2]"), "{saved}");
    assert!(saved.contains("rotation = [0, 1, 0, 0]"), "{saved}");
    assert!(saved.contains("# Keep this too."), "{saved}");

    click(&mut app, "luna.editor.undo");
    platform_frame(&mut app);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        SCENE.replace("[1.0, 1.0, 1.0]", "[2, 2, 2]")
    );
    click(&mut app, "luna.editor.undo");
    platform_frame(&mut app);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), SCENE);
    assert_eq!(
        app.registry.get::<Transform>(target).unwrap().scale,
        [1.0; 3]
    );
}

#[test]
fn a_third_party_change_to_the_same_field_blocks_editor_save_and_undo() {
    for saved in [false, true] {
        let (mut app, path) = fixture(if saved {
            "conflict-saved"
        } else {
            "conflict-live"
        });
        let target = inspect_crate(&mut app);
        submit(&mut app, TRANSLATION, "7, 0, 0");
        if saved {
            click(&mut app, "luna.editor.save");
            platform_frame(&mut app);
        }
        let before = std::fs::read(&path).unwrap();
        eval(
            &mut app,
            r#"
            import { Transform } from "luna.scene";
            luna.registry.set(args, Transform, { translation: [9, 0, 0] });
            "#,
            json!(target.to_bits()),
        );
        for button in ["save", "undo"] {
            click(&mut app, &format!("luna.editor.{button}"));
            platform_frame(&mut app);
            let status = text(&mut app, "luna.editor.status");
            if button == "undo" || !saved {
                assert!(
                    status.contains("translation") && status.contains("changed"),
                    "{status}"
                );
            }
            assert_eq!(
                app.registry.get::<Transform>(target).unwrap().translation,
                [9.0, 0.0, 0.0]
            );
            assert_eq!(std::fs::read(&path).unwrap(), before);
        }
    }
}

#[test]
fn each_saved_edit_of_the_same_field_has_a_working_inverse() {
    let (mut app, path) = fixture("same-field-undos");
    let target = inspect_crate(&mut app);
    let expected_source = |x| SCENE.replace("[1, 0, 0]", &format!("[{x}, 0, 0]"));
    let batches: [&[i32]; 2] = [&[3], &[4, 7]];
    for batch in batches {
        for x in batch {
            submit(&mut app, TRANSLATION, &format!("{x}, 0, 0"));
        }
        click(&mut app, "luna.editor.save");
        platform_frame(&mut app);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            expected_source(*batch.last().unwrap())
        );
    }
    for x in [4, 3, 1] {
        click(&mut app, "luna.editor.undo");
        platform_frame(&mut app);
        assert_eq!(
            app.registry.get::<Transform>(target).unwrap().translation,
            [x as f32, 0.0, 0.0]
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), expected_source(x));
        if x == 4 {
            let log = actions(&mut app);
            let source = log
                .iter()
                .filter_map(|action| action["inverses"].as_array())
                .flatten()
                .map(|inverse| &inverse["args"]["args"]["operations"][0]["restore"])
                .find(|change| change["after"] == json!(["4", "0", "0"]))
                .unwrap();
            assert_eq!(source["source"]["before"], "[3, 0, 0]");
            assert_eq!(source["source"]["after"], "[4, 0, 0]");
        }
    }
}

fn submit(app: &mut App, field: &str, value: &str) {
    queue_submit(app, field, value);
    platform_frame(app);
}

fn queue_submit(app: &mut App, field: &str, value: &str) {
    click(app, field);
    app.invoke(
        "platform.input.simulate",
        json!({ "events": [
            { "type": "key", "code": "KeyA", "key": "a", "modifiers": { "ctrl": true } },
            { "type": "text", "text": value },
            { "type": "key", "code": "Enter", "key": "Enter" },
        ] }),
    )
    .unwrap();
}

#[test]
fn submitting_a_reflected_field_changes_the_registry_in_that_frame() {
    let (mut app, path) = fixture("live-field");
    let target = named(&app, "crate").unwrap();
    load_editor(&mut app);
    for _ in 0..2 {
        platform_frame(&mut app);
    }
    click(
        &mut app,
        &format!("luna.editor.entity.{}", target.to_bits()),
    );
    for _ in 0..2 {
        platform_frame(&mut app);
    }

    assert_eq!(text(&mut app, TRANSLATION), "1, 0, 0");
    submit(&mut app, TRANSLATION, "7, 0, 0");
    assert_eq!(
        app.registry.get::<Transform>(target).unwrap().translation,
        [7.0, 0.0, 0.0]
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), SCENE);
}

#[test]
fn the_inspector_refreshes_idle_fields_without_replacing_an_active_draft() {
    let (mut app, _) = fixture("live-refresh");
    let target = inspect_crate(&mut app);
    let write = |app: &mut App, x| {
        eval(
            app,
            r#"
            import { Transform } from "luna.scene";
            luna.registry.set(args.target, Transform, { translation: [args.x, 0, 0] });
        "#,
            json!({ "target": target.to_bits(), "x": x }),
        );
    };
    write(&mut app, 2);
    platform_frame(&mut app);
    assert_eq!(text(&mut app, TRANSLATION), "2, 0, 0");

    click(&mut app, TRANSLATION);
    app.invoke(
        "platform.input.simulate",
        json!({ "events": [
        { "type": "key", "code": "KeyA", "key": "a", "modifiers": { "ctrl": true } },
        { "type": "text", "text": "7, 0, 0" }
    ] }),
    )
    .unwrap();
    platform_frame(&mut app);
    write(&mut app, 3);
    platform_frame(&mut app);
    assert_eq!(text(&mut app, TRANSLATION), "7, 0, 0");

    app.invoke(
        "platform.input.simulate",
        json!({ "events": [
        { "type": "key", "code": "Escape", "key": "Escape" }
    ] }),
    )
    .unwrap();
    platform_frame(&mut app);
    assert_eq!(text(&mut app, TRANSLATION), "3, 0, 0");
}

component! {
    #[derive(Default)]
    pub struct Appearance {
        #[values(hidden = 0, shown = 1)] pub mode: u32,
        #[flags(active = 1, highlighted = 2)] pub layers: u32,
        #[color(srgb)] pub tint: [f32; 4],
        pub target: Option<Entity>,
    }
}

#[test]
fn reflected_hints_expose_choices_a_swatch_and_a_named_entity_reference() {
    let (mut app, _) = fixture("field-hints");
    let target = named(&app, "crate").unwrap();
    app.registry.register::<Appearance>();
    app.registry.insert(target, (Appearance::default(),));
    load_editor(&mut app);
    for _ in 0..2 {
        platform_frame(&mut app);
    }
    click(
        &mut app,
        &format!("luna.editor.entity.{}", target.to_bits()),
    );
    for _ in 0..2 {
        platform_frame(&mut app);
    }

    let mode = "luna.editor.field.luna::Appearance.mode";
    let layers = "luna.editor.field.luna::Appearance.layers";
    let tint = "luna.editor.field.luna::Appearance.tint";
    let reference = "luna.editor.field.luna::Appearance.target";
    let mode_node = named(&app, mode).unwrap();
    let tooltip = app.registry.blob_id(luna_ui::TOOLTIP_BLOB).unwrap();
    let choices = app.registry.blob(mode_node, tooltip).unwrap();
    assert_eq!(
        std::str::from_utf8(choices).unwrap(),
        "Choices — hidden, shown"
    );

    submit(&mut app, mode, "shown");
    submit(&mut app, layers, "active | highlighted");
    submit(&mut app, tint, "#804020ff");
    submit(&mut app, reference, "crate");
    let row = *app.registry.get::<Appearance>(target).unwrap();
    assert_eq!(row.mode, 1);
    assert_eq!(row.layers, 3);
    assert_eq!(row.tint, [128.0 / 255.0, 64.0 / 255.0, 32.0 / 255.0, 1.0]);
    assert_eq!(row.target, Some(target));
    assert_eq!(
        text(&mut app, reference),
        format!("crate #{}", target.to_bits())
    );
    let swatch = named(&app, "luna.editor.swatch.luna::Appearance.tint").unwrap();
    assert_eq!(
        app.registry
            .get::<luna_ui::UiColorRect>(swatch)
            .unwrap()
            .color,
        row.tint
    );
}

#[test]
fn the_editor_tree_selects_a_child_and_shows_its_nearest_file_location() {
    let (mut app, _) = fixture_with(
        "tree",
        &[(
            "nested.scene",
            "# Nested scene.\n[scene]\nid = \"123456789a\"\n\n[[entity]]\nname = \"handle\"\n",
        )],
    );
    let parent = named(&app, "crate").unwrap().to_bits();
    app.invoke(
        "scene.load",
        json!({ "path": "nested.scene", "parent": parent }),
    )
    .unwrap();
    let child = named(&app, "handle").unwrap().to_bits();
    load_editor(&mut app);
    platform_frame(&mut app);
    platform_frame(&mut app);

    assert_eq!(
        text(&mut app, &format!("luna.editor.entity.{parent}")),
        "crate  main.scene"
    );
    let row = format!("luna.editor.entity.{child}");
    assert_eq!(text(&mut app, &row), "handle  nested.scene");
    click(&mut app, &row);
    platform_frame(&mut app);
    assert_eq!(selection(&mut app), child);
    assert_eq!(text(&mut app, "luna.editor.source"), "nested.scene:5:1");
}

#[test]
fn an_inherited_prefab_part_shows_the_file_where_it_is_written() {
    let (mut app, _) = fixture_with(
        "prefab-source",
        &[
            (
                "box.scene",
                "[scene]\nid = \"123456789a\"\n\n[[entity]]\nname = \"lid\"\n",
            ),
            (
                "placed.scene",
                "[scene]\nid = \"123456789b\"\n\n[[entity]]\nname = \"box\"\nfrom = \"@box.scene#123456789a\"\n",
            ),
        ],
    );
    app.invoke("scene.load", json!({ "path": "placed.scene" }))
        .unwrap();
    let lid = named(&app, "lid").unwrap().to_bits();
    load_editor(&mut app);
    platform_frame(&mut app);
    platform_frame(&mut app);
    click(&mut app, &format!("luna.editor.entity.{lid}"));
    platform_frame(&mut app);
    assert_eq!(selection(&mut app), lid);
    assert_eq!(text(&mut app, "luna.editor.source"), "box.scene:4:1");
}

#[test]
fn moving_a_scene_refreshes_tree_labels_and_the_selected_source_location() {
    let (mut app, _) = fixture("move-source");
    let target = inspect_crate(&mut app);
    app.invoke(
        "asset.move",
        json!({ "from": "main.scene", "to": "scenes/moved.scene" }),
    )
    .unwrap();
    platform_frame(&mut app);
    assert_eq!(
        text(&mut app, "luna.editor.source"),
        "scenes/moved.scene:5:1"
    );
    assert_eq!(
        text(
            &mut app,
            &format!("luna.editor.entity.{}", target.to_bits())
        ),
        "crate  scenes/moved.scene"
    );
    assert_eq!(selection(&mut app), target.to_bits());
}

#[test]
fn the_editor_selects_and_pops_out_at_the_invoke_boundary() {
    let (mut app, _) = fixture("selection");
    let target = named(&app, "crate").unwrap().to_bits();
    load_editor(&mut app);
    assert!(named(&app, PANEL).is_none());
    platform_frame(&mut app);
    let panel = named(&app, PANEL).unwrap();
    assert_eq!(selection(&mut app), 0);
    assert!(
        !app.registry
            .get::<luna_ui::UiWindow>(panel)
            .unwrap()
            .force_native
    );

    platform_frame(&mut app);
    for control in [NEXT, POPOUT] {
        let entity = named(&app, control).unwrap().to_bits();
        app.invoke("ui.input.click", json!({ "entity": entity }))
            .unwrap();
    }
    assert_eq!(selection(&mut app), 0);
    let before = actions(&mut app).len();
    platform_frame(&mut app);
    assert_eq!(selection(&mut app), target);
    assert!(
        app.registry
            .get::<luna_ui::UiWindow>(panel)
            .unwrap()
            .force_native
    );
    assert_eq!(actions(&mut app).len(), before + 1);
    platform_frame(&mut app);
    assert_eq!(actions(&mut app).len(), before + 1, "idle frame");
}

#[test]
fn restoring_a_snapshot_from_before_opening_rebuilds_the_editor() {
    let (mut app, _) = fixture("restore");
    let snapshot = app
        .invoke("ecs.snapshot.save", json!({ "channels": true }))
        .unwrap();
    load_editor(&mut app);
    app.update();
    app.update();
    press(&mut app, NEXT);
    app.update();
    assert_ne!(selection(&mut app), 0);

    app.invoke("ecs.snapshot.restore", snapshot).unwrap();
    assert!(named(&app, PANEL).is_none());
    app.update();
    assert_eq!(selection(&mut app), 0);
    app.update();
    press(&mut app, NEXT);
    app.update();
    assert_eq!(selection(&mut app), named(&app, "crate").unwrap().to_bits());
}

#[test]
fn restoring_a_snapshot_keeps_fresh_editor_input_and_skips_saved_events() {
    for channels in [true, false] {
        let (mut app, _) = fixture(&format!("restored-editor-input-{channels}"));
        load_editor(&mut app);
        platform_frame(&mut app);
        platform_frame(&mut app);
        let panel = named(&app, PANEL).unwrap();
        let target = named(&app, "crate").unwrap();
        press(&mut app, POPOUT);
        let snapshot = app
            .invoke("ecs.snapshot.save", json!({ "channels": channels }))
            .unwrap();
        app.invoke("ecs.snapshot.restore", snapshot).unwrap();
        press(&mut app, NEXT);
        platform_frame(&mut app);
        assert_eq!(selection(&mut app), target.to_bits());
        assert!(
            !app.registry
                .get::<luna_ui::UiWindow>(panel)
                .unwrap()
                .force_native
        );
    }
}

#[test]
fn a_queued_pop_out_does_not_change_a_window_replaced_at_the_same_boundary() {
    let (mut app, _) = fixture("replaced-window");
    load_editor(&mut app);
    app.update();
    app.update();
    let panel = named(&app, PANEL).unwrap();
    press(&mut app, POPOUT);
    luna::luna_app::invoke_async(
        &mut app.registry,
        "script.eval",
        json!({
            "code": r#"
                import { Name } from "luna.scene";
                const Selection = luna.registry.handle("luna-editor::Selection");
                luna.registry.remove(args, Selection);
                luna.registry.set(args, Name, { name: "game.window" });
            "#,
            "args": panel.to_bits()
        }),
    )
    .unwrap();

    app.update();
    assert_eq!(named(&app, "game.window"), Some(panel));
    assert!(
        !app.registry
            .get::<luna_ui::UiWindow>(panel)
            .unwrap()
            .force_native
    );
}

#[test]
fn a_button_with_the_same_name_in_another_window_does_not_control_the_editor() {
    let (mut app, _) = fixture("foreign-button");
    let foreign = eval(
        &mut app,
        r#"
        import { blob, utf8 } from "luna";
        import { Name } from "luna.scene";
        import { UiKind, UiPlace, UiWindow } from "luna.ui";
        const window = luna.registry.spawn([
            [UiKind, { kind: "window" }],
            [UiWindow, { position: [400, 72], size: [272, 152] }],
        ]);
        const button = luna.registry.spawn([
            [Name, { name: args }],
            [UiKind, { kind: "button" }],
            [UiPlace, { offsets: [12, 96, 260, 140] }],
        ]);
        luna.registry.attach(button, window);
        luna.registry.setBlob(button, blob("luna-ui::text"), utf8("Game button"));
        return button;
        "#,
        json!(POPOUT),
    );
    let foreign = Entity::from_bits(foreign.as_u64().unwrap()).unwrap();
    load_editor(&mut app);
    app.update();
    app.update();

    let panel = named(&app, PANEL).unwrap();
    let pop_out = app.registry.symbol(POPOUT).unwrap();
    let control = app
        .registry
        .children(panel)
        .find(|&e| {
            app.registry
                .get::<Name>(e)
                .is_some_and(|name| name.name == pop_out.0)
        })
        .unwrap();
    let before = actions(&mut app).len();
    press_node(&mut app, foreign);
    app.update();
    assert_eq!(actions(&mut app).len(), before);

    press_node(&mut app, control);
    app.update();
    assert!(
        app.registry
            .get::<luna_ui::UiWindow>(panel)
            .unwrap()
            .force_native
    );
    assert_eq!(
        luna_ui::text::text(&mut app.registry, control),
        "Dock Panel"
    );
    assert_eq!(
        luna_ui::text::text(&mut app.registry, foreign),
        "Game button"
    );
}

#[test]
fn replaying_the_editors_invocations_reproduces_rows_and_scene_file() {
    let (mut edited, edited_path) = fixture("record");
    let (mut replay, replay_path) = fixture("replay");
    let target = named(&edited, "crate").unwrap();
    assert_eq!(named(&replay, "crate"), Some(target));
    load_editor(&mut edited);
    load_editor(&mut replay);
    replay.disable_module(EDITOR).unwrap();

    let mut replayed = 0;
    let start = luna::luna_platform::Instant::now();
    let mut time = luna::Time::new(start);
    let mut frame = 0;
    let mut replay_frame = |edited: &mut App, replay: &mut App| {
        frame += 1;
        time.tick(start + std::time::Duration::from_millis(frame * 10));
        let run = |app: &mut App| {
            luna::step(
                app,
                luna::PlatformFrame {
                    events: vec![],
                    time,
                },
            );
        };
        run(edited);
        let log = actions(edited);
        assert!(log.len() - replayed <= 1);
        for action in &log[replayed..] {
            luna::luna_app::invoke_async_from(
                &mut replay.registry,
                action["id"].as_str().unwrap(),
                action["args"].clone(),
                EDITOR,
            )
            .unwrap();
        }
        replayed = log.len();
        run(replay);
    };
    for _ in 0..2 {
        replay_frame(&mut edited, &mut replay);
    }
    for app in [&mut edited, &mut replay] {
        click(app, &format!("luna.editor.entity.{}", target.to_bits()));
    }
    for _ in 0..2 {
        replay_frame(&mut edited, &mut replay);
    }
    for app in [&mut edited, &mut replay] {
        queue_submit(app, TRANSLATION, "7, 0, 0");
    }
    replay_frame(&mut edited, &mut replay);

    for app in [&mut edited, &mut replay] {
        assert_eq!(
            app.registry.get::<Transform>(target).unwrap().translation,
            [7.0, 0.0, 0.0]
        );
        // A game or agent may make independent writes between editor invocations.
        eval(
            app,
            r#"
            import { Transform } from "luna.scene";
            luna.registry.set(args, Transform, { scale: [2, 3, 4] });
        "#,
            json!(target.to_bits()),
        );
    }
    assert_eq!(std::fs::read(&edited_path).unwrap(), SCENE.as_bytes());

    for app in [&mut edited, &mut replay] {
        click(app, "luna.editor.save");
    }
    replay_frame(&mut edited, &mut replay);
    let saved = SCENE.replace("[1, 0, 0]", "[7, 0, 0]");
    assert_eq!(std::fs::read(&edited_path).unwrap(), saved.as_bytes());
    assert_eq!(std::fs::read(&replay_path).unwrap(), saved.as_bytes());

    for app in [&mut edited, &mut replay] {
        click(app, "luna.editor.undo");
    }
    replay_frame(&mut edited, &mut replay);
    let log = actions(&mut edited);
    let inverse = log
        .iter()
        .find_map(|entry| entry["inverses"].as_array())
        .unwrap();
    assert_eq!(
        log.last().unwrap()["args"]["args"]["operations"][0],
        inverse[0]["args"]["args"]["operations"][0],
    );
    for app in [&mut edited, &mut replay] {
        assert_eq!(selection(app), target.to_bits());
        assert_eq!(text(app, TRANSLATION), "1, 0, 0");
        let transform = app.registry.get::<Transform>(target).unwrap();
        assert_eq!(transform.translation, [1.0, 0.0, 0.0]);
        assert_eq!(transform.scale, [2.0, 3.0, 4.0]);
    }
    for app in [&mut edited, &mut replay] {
        click(app, "luna.editor.play");
    }
    replay_frame(&mut edited, &mut replay);
    edited.disable_module(EDITOR).unwrap();
    for app in [&mut edited, &mut replay] {
        luna::step(
            app,
            luna::PlatformFrame {
                events: vec![],
                time,
            },
        );
    }
    assert!(
        edited.registry.snapshot(false) == replay.registry.snapshot(false),
        "complete recorded and replayed Registry snapshots differ"
    );
    assert_eq!(std::fs::read(&edited_path).unwrap(), SCENE.as_bytes());
    assert_eq!(std::fs::read(&replay_path).unwrap(), SCENE.as_bytes());
}

const VIEW_SCENE: &str = r#"# Keep this comment.
[scene]
id = "4nqfxpn5nv"

[[entity]]
name = "camera"
Transform = { translation = [0, 0, 5] }
Camera = { active = 1 }

[[entity]]
name = "crate"
Transform = { translation = [3, 0, 0], rotation = [0, 0, 0, 1], scale = [1, 1, 1] } # Keep this too.
"#;

fn rendered_fixture(name: &str) -> (App, PathBuf) {
    let (app, path) = fixture(name);
    let project_path = path.with_file_name("luna.project");
    drop(app);
    std::fs::write(
        &project_path,
        PROJECT.replace(
            "\"luna.ui\", \"luna.script\"",
            "\"luna.ui\", \"luna.script\", \"luna.renderer\"",
        ),
    )
    .unwrap();
    std::fs::write(&path, VIEW_SCENE).unwrap();
    (open_rendered_project(project_path), path)
}

fn open_rendered_project(project_path: PathBuf) -> App {
    use luna::luna_renderer::{Backend, RendererConfig, RendererModule, Target};
    let renderer = |app: &mut App| {
        app.add_module(RendererModule::new(RendererConfig {
            target: Target::Offscreen {
                width: 1280,
                height: 720,
            },
            backend: if cfg!(feature = "vulkan") {
                Backend::Vulkan
            } else {
                Backend::WebGpu
            },
            ..RendererConfig::default()
        }))
    };
    let mut app = Project::open(project_path)
        .unwrap()
        .app(&[("luna.renderer", &renderer)])
        .unwrap();
    luna_ui::set_screen_size(&mut app.registry, [1024.0, 576.0], 1.25);
    let target = named(&app, "crate").unwrap();
    eval(
        &mut app,
        r#"
        import { MeshInstance } from "luna.renderer";
        const mesh = luna.api("luna.renderer.procedural.v1").sphere({ subdivisions: 4 }).mesh;
        luna.registry.insert(args, MeshInstance, { mesh });
        "#,
        json!(target.to_bits()),
    );
    app
}

fn input(app: &mut App, events: Value) {
    app.invoke("platform.input.simulate", json!({ "events": events }))
        .unwrap();
    platform_frame(app);
}

#[test]
fn editor_input_stays_out_of_game_actions_and_releases_on_play_and_unload() {
    use luna::luna_platform_module::{Action, ActionSet, action, set_actions};
    let (mut app, _) = fixture("game-actions");
    set_actions(
        &mut app.registry,
        &json!({ "actions": { "shoot": { "bindings": ["mouse:Left"] } } }),
    )
    .unwrap();
    set_actions(
        &mut app.registry,
        &json!({
            "set": "special", "actions": { "swap": { "bindings": ["mouse:Left"] } }
        }),
    )
    .unwrap();
    let shoot = action(&mut app.registry, "shoot").unwrap();
    let accept = action(&mut app.registry, "ui_accept").unwrap();
    let swap = action(&mut app.registry, "swap").unwrap();
    let gameplay = app.registry.parent(shoot).unwrap();
    let special = app.registry.parent(swap).unwrap();
    let ui = app.registry.parent(accept).unwrap();
    app.registry.get_mut::<ActionSet>(gameplay).unwrap().enabled = 2;
    app.registry.get_mut::<ActionSet>(special).unwrap().enabled = 0;
    let enabled = |app: &App, set| app.registry.get::<ActionSet>(set).unwrap().enabled;

    load_editor(&mut app);
    for _ in 0..3 {
        platform_frame(&mut app);
    }
    assert_eq!(enabled(&app, gameplay), 0);
    assert_eq!(enabled(&app, ui), 1);
    click(&mut app, NEXT);
    platform_frame(&mut app);
    assert_ne!(selection(&mut app), 0, "the click still reached the panel");
    assert_eq!(app.registry.get::<Action>(shoot).unwrap().presses, 0);

    set_actions(
        &mut app.registry,
        &json!({ "set": "late", "actions": { "dodge": { "bindings": ["mouse:Left"] } } }),
    )
    .unwrap();
    let dodge = action(&mut app.registry, "dodge").unwrap();
    let late = app.registry.parent(dodge).unwrap();
    app.registry.get_mut::<ActionSet>(gameplay).unwrap().enabled = 2;
    click(&mut app, NEXT);
    platform_frame(&mut app);
    assert_eq!(app.registry.get::<Action>(dodge).unwrap().presses, 0);
    assert_eq!(app.registry.get::<Action>(shoot).unwrap().presses, 0);

    let play = json!([{ "type": "key", "code": "F8", "key": "F8" }]);
    input(&mut app, play.clone());
    assert_eq!(enabled(&app, gameplay), 2);
    assert_eq!(enabled(&app, special), 0);
    assert_eq!(enabled(&app, late), 1);
    input(
        &mut app,
        json!([
            { "type": "pointer_moved", "x": 150, "y": 120 },
            { "type": "mouse_button", "button": "Left", "pressed": true },
            { "type": "mouse_button", "button": "Left", "pressed": false }
        ]),
    );
    assert_eq!(app.registry.get::<Action>(shoot).unwrap().presses, 1);

    input(&mut app, play);
    assert_eq!(enabled(&app, gameplay), 0);
    app.disable_module(EDITOR).unwrap();
    platform_frame(&mut app);
    assert_eq!(enabled(&app, gameplay), 2);
    assert_eq!(enabled(&app, special), 0);
}

#[test]
fn disabling_the_script_host_right_after_opening_releases_the_game() {
    use luna::luna_platform_module::{ActionSet, action};
    let (mut app, _) = fixture("early-editor-unload");
    let jump = action(&mut app.registry, "jump").unwrap();
    let gameplay = app.registry.parent(jump).unwrap();
    load_editor(&mut app);
    platform_frame(&mut app);
    assert_eq!(app.registry.get::<ActionSet>(gameplay).unwrap().enabled, 0);

    let panel = named(&app, PANEL).unwrap();
    app.invoke("module.disable", json!({ "name": "luna.script" }))
        .unwrap();
    assert_eq!(app.registry.get::<ActionSet>(gameplay).unwrap().enabled, 1);
    assert!(
        !app.registry
            .get::<luna_ui::UiCanvas>(panel)
            .unwrap()
            .visible
    );
}

#[test]
fn disabling_the_editor_from_eval_releases_the_game_and_hides_the_panel() {
    use luna::luna_platform_module::{ActionSet, GameplayInputBlocked, action};
    use luna::luna_renderer::Highlight;
    let (mut app, _) = rendered_fixture("eval-editor-unload");
    let target = named(&app, "crate").unwrap();
    load_editor(&mut app);
    for _ in 0..3 {
        platform_frame(&mut app);
    }
    input(
        &mut app,
        json!([pointer([1035.0, 360.0]), left(true), left(false)]),
    );
    for _ in 0..3 {
        platform_frame(&mut app);
    }
    assert_eq!(selection(&mut app), target.to_bits());
    let panel = named(&app, PANEL).unwrap();
    let owner = app.registry.find_singleton(EDITOR).unwrap();
    let jump = action(&mut app.registry, "jump").unwrap();
    let gameplay = app.registry.parent(jump).unwrap();
    assert_eq!(app.registry.get::<ActionSet>(gameplay).unwrap().enabled, 0);
    assert!(app.registry.get::<GameplayInputBlocked>(owner).is_some());
    assert!(app.registry.get::<Highlight>(target).is_some());

    assert_eq!(
        eval(
            &mut app,
            r#"return luna.invoke("module.disable", { name: "luna.editor" }).state;"#,
            Value::Null,
        ),
        json!("disabled"),
    );

    assert_eq!(app.registry.get::<ActionSet>(gameplay).unwrap().enabled, 1);
    assert!(app.registry.get::<GameplayInputBlocked>(owner).is_none());
    assert!(app.registry.get::<Highlight>(target).is_none());
    assert!(
        !app.registry
            .get::<luna_ui::UiCanvas>(panel)
            .unwrap()
            .visible
    );
}

#[test]
fn disabling_the_editor_before_its_queued_first_frame_keeps_the_game_running() {
    use luna::luna_platform_module::{ActionSet, action};
    let (mut app, _) = fixture("queued-editor-unload");
    let jump = action(&mut app.registry, "jump").unwrap();
    let gameplay = app.registry.parent(jump).unwrap();
    load_editor(&mut app);

    luna_app::invoke_async(
        &mut app.registry,
        "module.disable",
        json!({ "name": EDITOR }),
    )
    .unwrap();
    platform_frame(&mut app);

    assert_eq!(
        app.module_state(EDITOR),
        Some(luna_app::ModuleState::Disabled)
    );
    assert_eq!(app.registry.get::<ActionSet>(gameplay).unwrap().enabled, 1);
    assert!(named(&app, PANEL).is_none());
}

#[test]
fn game_view_click_matches_the_agents_pixel_pick_and_shows_its_source() {
    use luna::luna_renderer::{Highlight, RenderPickResult};
    let (mut app, _) = rendered_fixture("game-pick");
    load_editor(&mut app);
    for _ in 0..3 {
        platform_frame(&mut app);
    }

    let point = [1035, 360];
    let request = eval(
        &mut app,
        r#"
        import { RenderPick } from "luna.renderer";
        return luna.registry.spawn([[RenderPick, { point: args }]]);
        "#,
        json!(point),
    );
    input(
        &mut app,
        json!([
            { "type": "pointer_moved", "x": point[0], "y": point[1] },
            { "type": "mouse_button", "button": "Left", "pressed": true },
            { "type": "mouse_button", "button": "Left", "pressed": false }
        ]),
    );
    let request = Entity::from_bits(request.as_u64().unwrap()).unwrap();
    let hit = app
        .registry
        .get::<RenderPickResult>(request)
        .unwrap()
        .entity;
    let target = named(&app, "crate").unwrap();
    assert_eq!(hit, Some(target), "pixel used by both callers");
    for _ in 0..2 {
        platform_frame(&mut app);
    }

    assert_eq!(selection(&mut app), target.to_bits());
    assert_eq!(text(&mut app, "luna.editor.current"), "crate");
    let source = text(&mut app, "luna.editor.source");
    assert!(source.starts_with("main.scene:10:"), "{source}");
    assert!(app.registry.get::<Highlight>(target).is_some());

    input(
        &mut app,
        json!([
            { "type": "pointer_moved", "x": 1250, "y": 680 },
            { "type": "mouse_button", "button": "Left", "pressed": true },
            { "type": "mouse_button", "button": "Left", "pressed": false }
        ]),
    );
    for _ in 0..2 {
        platform_frame(&mut app);
    }
    assert_eq!(selection(&mut app), 0);
    assert!(app.registry.get::<Highlight>(target).is_none());
}

fn gizmo_point(app: &App, tool: &str) -> [f32; 2] {
    let name = format!("luna.editor.gizmo.{tool}");
    let handle = named(app, &name).unwrap_or_else(|| panic!("{tool} gizmo is missing"));
    let rect = app.registry.get::<luna_ui::UiRect>(handle).unwrap();
    let global = app.registry.get::<luna_ui::UiGlobal>(handle).unwrap();
    assert!(global.flags & luna_ui::GLOBAL_VISIBLE_IN_TREE != 0);
    std::array::from_fn(|i| (global.xform[4 + i] + rect.size[i] / 2.0) * 1.25)
}

fn pointer(at: [f32; 2]) -> Value {
    json!({ "type": "pointer_moved", "x": at[0], "y": at[1] })
}

fn left(pressed: bool) -> Value {
    json!({ "type": "mouse_button", "button": "Left", "pressed": pressed })
}

#[test]
fn editing_and_leaving_play_work_without_the_renderer() {
    use luna::luna_platform_module::{ActionSet, action};
    use luna::luna_renderer::Highlight;
    let (mut app, _) = rendered_fixture("disabled-renderer");
    let target = named(&app, "crate").unwrap();
    let jump = action(&mut app.registry, "jump").unwrap();
    let gameplay = app.registry.parent(jump).unwrap();
    load_editor(&mut app);
    for _ in 0..3 {
        platform_frame(&mut app);
    }
    input(
        &mut app,
        json!([pointer([1035.0, 360.0]), left(true), left(false)]),
    );
    for _ in 0..3 {
        platform_frame(&mut app);
    }
    assert_eq!(selection(&mut app), target.to_bits());
    assert!(app.registry.get::<Highlight>(target).is_some());

    app.invoke("module.disable", json!({ "name": "luna.renderer" }))
        .unwrap();
    platform_frame(&mut app);
    submit(&mut app, TRANSLATION, "4, 0, 0");
    assert_eq!(
        app.registry.get::<Transform>(target).unwrap().translation,
        [4.0, 0.0, 0.0]
    );
    input(
        &mut app,
        json!([{ "type": "key", "code": "F8", "key": "F8" }]),
    );
    assert_eq!(app.registry.get::<ActionSet>(gameplay).unwrap().enabled, 1);
    assert!(app.registry.get::<Highlight>(target).is_none());
    assert!(
        !app.registry
            .get::<luna_ui::UiCanvas>(named(&app, PANEL).unwrap())
            .unwrap()
            .visible
    );
}

#[test]
fn rotating_under_a_mirrored_parent_keeps_the_screen_direction() {
    use luna::luna_scene::GlobalTransform;
    let (mut app, _) = rendered_fixture("mirrored-parent");
    let target = named(&app, "crate").unwrap();
    eval(
        &mut app,
        r#"
        import { Transform } from "luna.scene";
        const registry = luna.registry;
        const parent = registry.spawn([[Transform, { translation: [6, 0, 0], scale: [-1, 1, 1] }]]);
        registry.attach(parent, registry.parent(args));
        registry.attach(args, parent);
        "#,
        json!(target.to_bits()),
    );
    load_editor(&mut app);
    for _ in 0..3 {
        platform_frame(&mut app);
    }
    input(
        &mut app,
        json!([pointer([1035.0, 360.0]), left(true), left(false)]),
    );
    for _ in 0..3 {
        platform_frame(&mut app);
    }
    assert_eq!(selection(&mut app), target.to_bits());
    let [x, y] = gizmo_point(&app, "rotate");
    input(
        &mut app,
        json!([
            pointer([x, y]),
            left(true),
            pointer([x + 50.0, y]),
            left(false)
        ]),
    );
    platform_frame(&mut app);
    let axis = app.registry.get::<GlobalTransform>(target).unwrap().y_axis;
    assert!(axis[0] < -0.2, "{axis:?}");
}

#[test]
fn game_view_picks_and_gizmo_drags_replay_the_registry_and_transform_file_edits() {
    use luna::luna_platform_module::{ActionSet, action};
    use luna::luna_renderer::Highlight;
    let (mut app, path) = rendered_fixture("game-gizmo");
    let (mut replay, replay_path) = rendered_fixture("game-gizmo-replay");
    let target = named(&app, "crate").unwrap();
    load_editor(&mut app);
    load_editor(&mut replay);
    let live_update = luna::luna_app::testing::system_id(&replay, "luna.editor.update").unwrap();
    assert!(replay.remove_system(live_update));
    assert_eq!(named(&replay, "crate"), Some(target));

    let start = luna::luna_platform::Instant::now();
    let mut time = luna::Time::new(start);
    let mut frame = 0;
    let mut replayed = 0;
    let mut advance = |app: &mut App, replay: &mut App, events: Value| {
        frame += 1;
        time.tick(start + std::time::Duration::from_millis(frame * 16));
        for app in [&mut *app, &mut *replay] {
            if !events.is_null() {
                app.invoke("platform.input.simulate", json!({ "events": events }))
                    .unwrap();
            }
        }
        let step = |app: &mut App| {
            luna::step(
                app,
                luna::PlatformFrame {
                    events: vec![],
                    time,
                },
            );
        };
        step(app);
        let log = actions(app);
        assert!(log.len() - replayed <= 1);
        for action in &log[replayed..] {
            luna::luna_app::invoke_async_from(
                &mut replay.registry,
                action["id"].as_str().unwrap(),
                action["args"].clone(),
                EDITOR,
            )
            .unwrap();
        }
        replayed = log.len();
        step(replay);
    };
    for _ in 0..3 {
        advance(&mut app, &mut replay, Value::Null);
    }
    advance(
        &mut app,
        &mut replay,
        json!([pointer([1035.0, 360.0]), left(true), left(false)]),
    );
    for _ in 0..3 {
        advance(&mut app, &mut replay, Value::Null);
    }
    assert_eq!(selection(&mut app), target.to_bits());
    assert_eq!(selection(&mut replay), target.to_bits());
    assert!(
        replay
            .registry
            .get::<luna::luna_renderer::Highlight>(target)
            .is_some()
    );

    let transform = |app: &App| *app.registry.get::<Transform>(target).unwrap();
    let before = transform(&app);
    let [x, y] = gizmo_point(&app, "move");
    advance(&mut app, &mut replay, json!([pointer([x, y]), left(true)]));
    advance(
        &mut app,
        &mut replay,
        json!([pointer([x + 40.0, y]), left(false)]),
    );
    let moved = transform(&app);
    assert!((3.29..3.32).contains(&moved.translation[0]), "{moved:?}");
    assert!((moved.translation[1]).abs() < 0.001);
    assert!(moved.translation[2].abs() < 0.001);
    assert_eq!(moved.rotation, before.rotation);
    assert_eq!(moved.scale, before.scale);
    for app in [&mut app, &mut replay] {
        click(app, "luna.editor.save");
    }
    advance(&mut app, &mut replay, Value::Null);
    let saved = std::fs::read_to_string(&path).unwrap();
    let translation = regex::Regex::new(r"translation = \[3\.[^\]]+\]").unwrap();
    assert_ne!(saved, VIEW_SCENE);
    assert_eq!(
        translation.replace(&saved, "translation = [3, 0, 0]"),
        VIEW_SCENE
    );
    assert_eq!(std::fs::read_to_string(&replay_path).unwrap(), saved);

    let [x, y] = gizmo_point(&app, "rotate");
    advance(
        &mut app,
        &mut replay,
        json!([
            pointer([x, y]),
            left(true),
            pointer([x + 50.0, y]),
            left(false)
        ]),
    );
    let rotated = transform(&app);
    assert!(rotated.rotation[2].abs() > 0.15, "{rotated:?}");
    assert_eq!(rotated.translation, moved.translation);
    assert_eq!(rotated.scale, moved.scale);

    let [x, y] = gizmo_point(&app, "scale");
    advance(
        &mut app,
        &mut replay,
        json!([
            pointer([x, y]),
            left(true),
            pointer([x + 60.0, y]),
            left(false)
        ]),
    );
    let scaled = transform(&app);
    assert!(scaled.scale.iter().all(|&s| s > 1.25), "{scaled:?}");
    assert_eq!(scaled.translation, rotated.translation);
    assert_eq!(scaled.rotation, rotated.rotation);
    assert_eq!(transform(&replay), scaled);

    for app in [&mut app, &mut replay] {
        click(app, "luna.editor.save");
    }
    advance(&mut app, &mut replay, Value::Null);
    let saved_all = std::fs::read_to_string(&path).unwrap();
    assert_ne!(saved_all, saved);
    assert_eq!(std::fs::read_to_string(&replay_path).unwrap(), saved_all);
    let source_values = regex::Regex::new(r"rotation = \[[^\]]+\], scale = \[[^\]]+\]").unwrap();
    assert_eq!(
        source_values.replace(&saved_all, "rotation = [0, 0, 0, 1], scale = [1, 1, 1]"),
        saved
    );

    for app in [&mut app, &mut replay] {
        let jump = action(&mut app.registry, "jump").unwrap();
        let gameplay = app.registry.parent(jump).unwrap();
        let panel = named(app, PANEL).unwrap();
        assert!(app.registry.get::<Highlight>(target).is_some());
        assert_eq!(app.registry.get::<ActionSet>(gameplay).unwrap().enabled, 0);
        app.invoke("module.disable", json!({ "name": EDITOR }))
            .unwrap();
        assert!(app.registry.get::<Highlight>(target).is_none());
        assert!(
            !app.registry
                .get::<luna_ui::UiCanvas>(panel)
                .unwrap()
                .visible
        );
        assert_eq!(app.registry.get::<ActionSet>(gameplay).unwrap().enabled, 1);
        luna::step(
            app,
            luna::PlatformFrame {
                events: vec![],
                time,
            },
        );
    }
    assert!(
        app.registry.snapshot(false) == replay.registry.snapshot(false),
        "complete recorded and replayed Registry snapshots differ"
    );
}

#[test]
fn a_queued_game_tool_action_is_logged_before_the_later_inspector_edit() {
    let (mut app, _) = fixture("submitted-action-order");
    let target = inspect_crate(&mut app);
    let start = actions(&mut app).len();
    let code = r#"
        import { Transform } from "luna.scene";
        luna.registry.set(args, Transform, { translation: [5, 0, 0] });
    "#;
    luna::luna_app::invoke_async(
        &mut app.registry,
        "editor.action.submit",
        json!({
            "source": "sample.waypoints",
            "action": { "id": "script.eval", "args": { "code": code, "args": target.to_bits() } },
        }),
    )
    .unwrap();
    submit(&mut app, TRANSLATION, "7, 0, 0");

    assert_eq!(
        app.registry.get::<Transform>(target).unwrap().translation,
        [7.0, 0.0, 0.0]
    );
    let log = actions(&mut app);
    assert_eq!(log[start]["source"], "sample.waypoints");
    assert_eq!(log[start + 1]["source"], EDITOR);
}

#[test]
fn two_undo_presses_in_one_frame_follow_the_shared_edit_history() {
    let (mut app, _) = fixture("shared-undo");
    let target = inspect_crate(&mut app);
    let code = r#"
        import { Transform } from "luna.scene";
        luna.registry.set(args.entity, Transform, { translation: [args.x, 0, 0] });
    "#;
    let write = |x| {
        json!({ "id": "script.eval", "args": {
        "code": code, "args": { "entity": target.to_bits(), "x": x },
    } })
    };
    app.invoke(
        "editor.action.submit",
        json!({ "source": "sample.waypoints", "action": write(5), "inverse": write(1) }),
    )
    .unwrap();
    submit(&mut app, TRANSLATION, "7, 0, 0");
    assert!(matches!(
        app.invoke("editor.action.undo", json!({})),
        Err(luna::luna_app::CapError::NotFound(_))
    ));

    for _ in 0..2 {
        press(&mut app, "luna.editor.undo");
    }
    platform_frame(&mut app);
    assert_eq!(
        app.registry.get::<Transform>(target).unwrap().translation,
        [1.0, 0.0, 0.0]
    );
    assert_eq!(text(&mut app, TRANSLATION), "1, 0, 0");
}

#[test]
fn restoring_a_snapshot_discards_inverses_for_submitted_actions() {
    let (mut app, _) = fixture("restored-submitted-undo");
    let target = inspect_crate(&mut app);
    let snapshot = app.invoke("ecs.snapshot.save", json!({})).unwrap();
    let code = r#"
        import { Transform } from "luna.scene";
        luna.registry.set(args.entity, Transform, { translation: [args.x, 0, 0] });
    "#;
    let args = |x| json!({ "entity": target.to_bits(), "x": x });
    let write = |x| json!({ "id": "script.eval", "args": { "code": code, "args": args(x) } });
    let submit = |app: &mut App, x, before| {
        app.invoke(
            "editor.action.submit",
            json!({ "source": "sample.waypoints", "action": write(x), "inverse": write(before) }),
        )
        .unwrap();
    };
    eval(&mut app, code, args(3));
    submit(&mut app, 5, 3);

    app.invoke("ecs.snapshot.restore", snapshot).unwrap();
    assert!(named(&app, PANEL).is_some());
    assert!(matches!(
        app.invoke("editor.action.undo", json!({})),
        Err(luna_app::CapError::NotFound(_))
    ));
    let translation = |app: &App| app.registry.get::<Transform>(target).unwrap().translation;
    assert_eq!(translation(&app), [1.0, 0.0, 0.0]);

    submit(&mut app, 7, 1);
    assert_eq!(translation(&app), [7.0, 0.0, 0.0]);
    app.invoke("editor.action.undo", json!({})).unwrap();
    assert_eq!(translation(&app), [1.0, 0.0, 0.0]);
}

#[test]
fn the_editor_action_log_splits_large_results_at_the_invoke_boundary() {
    let (mut app, _) = fixture("action-log-pages");
    load_editor(&mut app);
    let update = luna_app::testing::system_id(&app, "luna.editor.update").unwrap();
    assert!(app.remove_system(update));
    const TOTAL: usize = 36;
    let large = "x".repeat(512 << 10);
    for index in 0..TOTAL {
        app.invoke(
            "editor.action.submit",
            json!({
                "source": "sample.waypoints",
                "action": {
                    "id": "module.list",
                    "args": { "padding": large, "index": index },
                },
            }),
        )
        .unwrap();
    }
    let page = invoke_at_boundary(&mut app, "editor.actions", json!({ "limit": 64 })).unwrap();
    assert_eq!(page["total"], TOTAL);
    let next = page["next"].as_u64().unwrap() as usize;
    assert!((1..TOTAL).contains(&next));
    let first = page["actions"].as_array().unwrap();
    assert_eq!(first.len(), next);
    assert_eq!(first[0]["args"]["index"], 0);
    assert_eq!(first[next - 1]["args"]["index"], next - 1);
    let page = app
        .invoke("editor.actions", json!({ "offset": next, "limit": 64 }))
        .unwrap();
    assert_eq!(page["actions"][0]["args"]["index"], next);
    assert_eq!(
        page["actions"][TOTAL - next - 1]["args"]["index"],
        TOTAL - 1
    );
    assert!(page["next"].is_null());
    let count = app.invoke("editor.actions", json!({ "limit": 0 })).unwrap();
    assert_eq!(count["total"], TOTAL);
    assert_eq!(count["actions"], json!([]));
}

#[test]
fn the_editor_action_log_returns_a_single_entry_that_fits_the_invoke_channel() {
    let (mut app, _) = fixture("large-single-action");
    load_editor(&mut app);
    let update = luna_app::testing::system_id(&app, "luna.editor.update").unwrap();
    assert!(app.remove_system(update));
    let padding = "x".repeat((15 << 20) + (512 << 10));
    invoke_at_boundary(
        &mut app,
        "editor.action.submit",
        json!({
            "source": "sample.waypoints",
            "action": { "id": "module.list", "args": { "padding": padding } },
        }),
    )
    .unwrap();
    let log = invoke_at_boundary(&mut app, "editor.actions", json!({})).unwrap();
    assert_eq!(log["total"], 1);
    assert_eq!(
        log["actions"][0]["args"]["padding"].as_str().unwrap().len(),
        padding.len()
    );
}

#[test]
fn the_editor_rejects_actions_that_cannot_be_logged_before_they_write() {
    let (mut app, _) = fixture("oversize-action");
    load_editor(&mut app);
    let target = named(&app, "crate").unwrap();
    let error = app.invoke(
        "editor.action.submit",
        json!({
            "source": "sample.waypoints",
            "action": {
                "id": "script.eval",
                "args": {
                    "code": r#"
                    import { Transform } from "luna.scene";
                    luna.registry.set(args, Transform, { translation: [5, 0, 0] });
                "#,
                    "args": target.to_bits(),
                },
            },
            "inverse": { "id": "module.list", "args": { "padding": "x".repeat(16 << 20) } },
        }),
    );
    assert!(matches!(error, Err(luna_app::CapError::InvalidArgs(_))));
    assert_eq!(
        app.registry.get::<Transform>(target).unwrap().translation,
        [1.0, 0.0, 0.0]
    );
    assert!(actions(&mut app).is_empty());
}

#[test]
fn a_failed_editor_action_replays_its_writes_and_adds_no_undo() {
    let (mut app, _) = fixture("failed-action");
    let (mut replay, _) = fixture("failed-action-replay");
    let target = named(&app, "crate").unwrap();
    load_editor(&mut app);
    load_editor(&mut replay);
    assert!(matches!(
        app.invoke("editor.action.submit", Value::Null),
        Err(luna::luna_app::CapError::InvalidArgs(_))
    ));
    assert!(actions(&mut app).is_empty());
    let error = app
        .invoke(
            "editor.action.submit",
            json!({
                "source": "sample.waypoints",
                "action": { "id": "script.eval", "args": {
                    "code": r#"
                        import { Status } from "luna";
                        import { Transform } from "luna.scene";
                        luna.registry.set(args, Transform, { translation: [5, 0, 0] });
                        throw new Status("CONFLICT", "The operation stopped after changing the position.");
                    "#,
                    "args": target.to_bits(),
                } },
                "inverse": { "id": "script.eval", "args": { "code": "return 0;" } },
            }),
        )
        .unwrap_err();
    assert!(matches!(error, luna::luna_app::CapError::Conflict(_)));
    let log = actions(&mut app);
    assert_eq!(log.len(), 1);
    let action = &log[0];
    assert_eq!(action["status"], error.status());
    assert!(action["inverses"].is_null());
    assert!(matches!(
        app.invoke("editor.action.undo", json!({})),
        Err(luna::luna_app::CapError::NotFound(_))
    ));

    replay.disable_module(EDITOR).unwrap();
    let replay_error = replay
        .invoke(action["id"].as_str().unwrap(), action["args"].clone())
        .unwrap_err();
    assert_eq!(replay_error.status(), error.status());
    for app in [app, replay] {
        assert_eq!(
            app.registry.get::<Transform>(target).unwrap().translation,
            [5.0, 0.0, 0.0]
        );
    }
}

#[test]
fn only_the_invocation_that_runs_is_logged_when_eval_is_recursive() {
    use luna::luna_app::CapError;
    let (mut app, _) = fixture("recursive-action");
    let target = named(&app, "crate").unwrap();
    load_editor(&mut app);
    let submit = json!({
        "source": "sample.waypoints",
        "action": { "id": "script.eval", "args": {
            "code": r#"
                import { Transform } from "luna.scene";
                luna.registry.set(args, Transform, { translation: [5, 0, 0] });
                luna.invoke("script.eval", { code: "return 0;" });
            "#,
            "args": target.to_bits(),
        } },
    });
    let refusal = app
        .invoke(
            "script.eval",
            json!({ "code": "return luna.invoke('editor.action.submit', args);", "args": submit }),
        )
        .unwrap_err();
    assert!(matches!(refusal, CapError::Denied(_)));
    assert!(actions(&mut app).is_empty());
    assert_eq!(
        app.registry.get::<Transform>(target).unwrap().translation,
        [1.0, 0.0, 0.0]
    );

    let executed = app.invoke("editor.action.submit", submit).unwrap_err();
    assert!(matches!(executed, CapError::Denied(_)));
    let log = actions(&mut app);
    assert_eq!(log.len(), 1);
    assert_eq!(log[0]["status"], executed.status());
    assert_eq!(
        app.registry.get::<Transform>(target).unwrap().translation,
        [5.0, 0.0, 0.0]
    );
}

#[test]
fn a_game_tool_queues_its_own_capability_at_the_invoke_boundary() {
    let (mut app, _) = fixture("queued-tool-capability");
    let target = named(&app, "crate").unwrap();
    load_editor(&mut app);
    let manifest = r#"{
        "module": { "name": "sample.queued", "version": "0.1.0", "script": "tool.js", "tooling": true },
        "requires": { "luna.editor": "^0.1" }
    }"#;
    let script = r#"
import { capability, system } from "luna";

export function load() {
    let queued;
    capability({ id: "waypoints.set", summary: "Set the waypoint position.", effects: "mutating" },
        (cx, args) => cx.invoke("script.eval", args));
    capability({ id: "waypoints.submit", summary: "Submit the tool's action.", effects: "mutating" },
        (cx, { immediate, args }) => {
            const action = { source: "sample.queued", action: { id: "waypoints.set", args } };
            if (immediate) return cx.invoke("editor.action.submit", action);
            queued = action;
        });
    system({ name: "waypoints.submit_queued", stage: "update", readsAll: true, run(cx) {
        if (!queued) return;
        cx.invoke("editor.action.submit", queued);
        queued = undefined;
    } });
}
"#;
    luna_script::load_files(&mut app, manifest, [("tool.js", script)]).unwrap();
    let args = json!({
        "code": r#"
            import { Transform } from "luna.scene";
            luna.registry.set(args, Transform, { translation: [5, 0, 0] });
        "#,
        "args": target.to_bits(),
    });
    assert!(matches!(
        app.invoke(
            "waypoints.submit",
            json!({ "immediate": true, "args": args })
        ),
        Err(luna::luna_app::CapError::WrongPhase(_))
    ));
    assert!(actions(&mut app).is_empty());

    app.invoke("waypoints.submit", json!({ "args": args }))
        .unwrap();
    platform_frame(&mut app);
    let log = actions(&mut app);
    let submitted = log
        .iter()
        .find(|entry| entry["source"] == "sample.queued")
        .unwrap();
    assert_eq!(submitted["id"], "waypoints.set");
    assert_eq!(submitted["args"], args);
    assert_eq!(submitted["origin"], "sample.queued");
    assert_eq!(
        app.registry.get::<Transform>(target).unwrap().translation,
        [5.0, 0.0, 0.0]
    );
}

#[test]
fn actions_that_panic_or_time_out_preserve_the_editor_and_its_log() {
    use luna::luna_app::CapError;
    let (mut app, _) = fixture("panicking-action");
    load_editor(&mut app);
    let cases = [
        (
            json!({ "code": "throw new Error('Waypoint edit stopped.');" }),
            CapError::Panic(String::new()).status(),
        ),
        (
            json!({ "code": "while (true) {}", "timeout_ms": 100 }),
            CapError::Limit(String::new()).status(),
        ),
    ];
    for (index, (args, status)) in cases.into_iter().enumerate() {
        let result = app.invoke(
            "editor.action.submit",
            json!({ "source": "sample.waypoints", "action": { "id": "script.eval", "args": args } }),
        );
        assert!(matches!(result, Err(CapError::Failed(_))), "{result:?}");
        let log = actions(&mut app);
        assert_eq!(log.len(), index + 1);
        assert_eq!(log[index]["status"], status);
    }
    platform_frame(&mut app);
    assert!(named(&app, PANEL).is_some());
}

#[test]
fn a_game_tool_submits_a_replayable_action_and_undoes_it() {
    let files = [
        (
            "tool/luna.module",
            r#"
[module]
name = "sample.waypoints"
version = "0.1.0"
script = "tool.js"
tooling = true

[requires]
"luna.editor" = "^0.1"
"#,
        ),
        (
            "tool/tool.js",
            r#"
import { capability } from "luna";

const code = `
import { Transform } from "luna.scene";
luna.registry.set(args.entity, Transform, { translation: [args.x, 0, 0] });
luna.invoke("scene.save", {
    root: args.root,
    path: "main.scene",
    fields: [{ entity: args.entity, component: Transform.name, field: "translation" }],
});
`;

export function load() {
    capability({
        id: "waypoints.tune",
        summary: "Set the selected waypoint's position.",
        effects: "mutating",
    }, (cx, { entity, root, x, previous }) => cx.invoke("editor.action.submit", {
        source: "sample.waypoints",
        action: { id: "script.eval", args: { code, args: { entity, root, x } } },
        inverse: { id: "script.eval", args: { code, args: { entity, root, x: previous } } },
    }));
}
"#,
        ),
    ];
    let (mut recorded, recorded_path) = fixture_with("submitted-action", &files);
    let (mut replay, replay_path) = fixture_with("submitted-action-replay", &files);
    load_editor(&mut recorded);
    load_editor(&mut replay);
    for (app, path) in [(&mut recorded, &recorded_path), (&mut replay, &replay_path)] {
        luna_script::load(app, path.with_file_name("tool/luna.module")).unwrap();
    }
    let target = named(&recorded, "crate").unwrap();
    let root = recorded.registry.parent(target).unwrap();
    let after = SCENE.replace("[1, 0, 0]", "[7, 0, 0]");
    recorded
        .invoke(
            "waypoints.tune",
            json!({ "entity": target.to_bits(), "root": root.to_bits(), "x": 7, "previous": 1 }),
        )
        .unwrap();
    assert_eq!(std::fs::read_to_string(&recorded_path).unwrap(), after);
    let log = actions(&mut recorded);
    let submitted = log.last().unwrap();
    assert_eq!(submitted["source"], "sample.waypoints");
    assert_eq!(submitted["id"], "script.eval");
    assert_eq!(submitted["args"]["args"]["x"], 7);
    assert_eq!(submitted["inverses"][0]["args"]["args"]["x"], 1);

    replay.disable_module("sample.waypoints").unwrap();
    replay.disable_module(EDITOR).unwrap();
    replay
        .invoke(submitted["id"].as_str().unwrap(), submitted["args"].clone())
        .unwrap();
    assert_eq!(std::fs::read_to_string(&replay_path).unwrap(), after);
    assert_eq!(
        replay.registry.get::<Transform>(target),
        recorded.registry.get::<Transform>(target),
    );

    recorded.invoke("editor.action.undo", json!({})).unwrap();
    assert_eq!(std::fs::read_to_string(&recorded_path).unwrap(), SCENE);
    let log = actions(&mut recorded);
    let undo = log.last().unwrap();
    assert_eq!(undo["args"], submitted["inverses"][0]["args"]);
    replay
        .invoke(undo["id"].as_str().unwrap(), undo["args"].clone())
        .unwrap();
    assert_eq!(std::fs::read_to_string(&replay_path).unwrap(), SCENE);
}

#[test]
fn a_pack_refuses_a_tooling_script_module() {
    use luna::luna_scene::{PackEntry, write_pack};
    let project = json!({
        "project": { "name": "Packed", "modules": ["luna.script"], "module_dirs": ["modules"] }
    });
    let manifest = json!({
        "module": {
            "name": "game.tool", "version": "0.1.0", "script": "main.js", "tooling": true
        }
    });
    let pack = write_pack(
        [
            ("project", "luna.json", project.to_string()),
            ("module", "modules/tool/module.json", manifest.to_string()),
            (
                "raw",
                "modules/tool/main.js",
                "export function load() {}".into(),
            ),
        ]
        .into_iter()
        .map(|(kind, path, data)| PackEntry {
            id: 0,
            kind: kind.into(),
            path: path.into(),
            data: data.into_bytes(),
        })
        .collect(),
    );
    let loaded = Project::from_pack(pack).unwrap().app(&[]);
    let Err(why) = loaded else {
        panic!("pack loaded a tooling module")
    };
    assert!(
        why.contains("game.tool") && why.contains("tooling"),
        "{why}"
    );
}

#[test]
fn editor_typescript_matches_committed_javascript() {
    use std::io::ErrorKind;
    use std::process::Command;

    match Command::new("node").arg("--version").output() {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            eprintln!("skipping the editor's TypeScript check because Node is not installed");
            return;
        }
        result => assert!(result.unwrap().status.success(), "node --version failed"),
    }

    let tsc = luna_js2rs::testing::tsc().unwrap_or_else(|why| panic!("{why}"));
    let (mut app, scene) = fixture("types");
    let root = scene.parent().unwrap();
    let types = root.join("types");
    for (file, text) in luna_script::declarations(&mut app) {
        let path = types.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let config = json!({
        "extends": "./types/tsconfig.json",
        "compilerOptions": { "noEmitOnError": true },
        "files": ["editor.ts", "types/lib.luna.d.ts"]
    });
    std::fs::write(root.join("tsconfig.json"), config.to_string()).unwrap();
    let source = Path::new(EDITOR_DIR);
    std::fs::copy(source.join("editor.ts"), root.join("editor.ts")).unwrap();

    let compiled = Command::new(tsc)
        .current_dir(root)
        .args(["--project", "tsconfig.json"])
        .output()
        .expect("run the TypeScript compiler");
    assert!(
        compiled.status.success(),
        "{}{}",
        String::from_utf8_lossy(&compiled.stdout),
        String::from_utf8_lossy(&compiled.stderr),
    );

    let generated = root.join("editor.js");
    let expected = std::fs::read(&generated).unwrap();
    assert!(
        std::fs::read(source.join("editor.js")).is_ok_and(|committed| committed == expected),
        "editor.js differs from the output of tsc; copy {} to {}",
        generated.display(),
        source.join("editor.js").display(),
    );
}
