use std::time::{Duration, Instant};

use luna_agent_link::AgentLink;
use luna_app::testing::{check_capabilities, check_module};
use luna_app::{
    App, CapabilityDesc, Effects, InvokeResult, Module, ModuleContext, ModuleError, ModuleManifest,
    invoke_result,
};
use luna_ecs::Component;
use luna_mcp::link::{EngineLink, LinkConfig};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

fn bind(rt: &Runtime, port: u16) -> EngineLink {
    rt.block_on(EngineLink::bind(LinkConfig {
        port,
        ..LinkConfig::default()
    }))
    .unwrap()
}

fn app_linked_to(port: u16) -> App {
    let mut app = App::new();
    app.add_module(AgentLink { port }).unwrap();
    app
}

/// Runs frames of the app loop until `done` holds.
fn run_until(app: &mut App, what: &str, mut done: impl FnMut(&mut App) -> bool) {
    let start = Instant::now();
    while !done(app) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timed out waiting for {what}"
        );
        app.update();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn has_capability(link: &EngineLink, id: &str) -> bool {
    link.catalog()
        .is_some_and(|c| c.capabilities.iter().any(|d| d.id == id))
}

#[test]
fn bridge_sees_the_catalog_and_invokes_capabilities_in_the_apps_registry() {
    let rt = Runtime::new().unwrap();
    let link = bind(&rt, 0);
    let mut app = app_linked_to(link.local_addr().port());

    run_until(&mut app, "the catalog", |_| {
        has_capability(&link, "ecs.snapshot.save")
    });
    assert!(has_capability(&link, "agent_link.get"));

    app.registry.intern("only.in.this.registry");
    let bridge = link.clone();
    let call = rt.spawn(async move {
        bridge
            .invoke("ecs.symbol.list", json!({}))
            .await
            .map_err(|e| e.to_string())
    });
    run_until(&mut app, "the invoke", |_| call.is_finished());
    let value = rt.block_on(call).unwrap().unwrap();
    assert!(
        value["symbols"]
            .as_array()
            .unwrap()
            .contains(&json!("only.in.this.registry"))
    );
}

struct Ping;

impl Module for Ping {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("test.ping", "0.1.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.capability(
            CapabilityDesc {
                summary: "Answers pong.".into(),
                ..CapabilityDesc::new("test.ping", Effects::ReadOnly)
            },
            |_, _| Ok(json!("pong")),
        )
    }
}

#[test]
fn registering_a_capability_makes_the_bridge_fetch_the_catalog_again() {
    let rt = Runtime::new().unwrap();
    let link = bind(&rt, 0);
    let mut app = app_linked_to(link.local_addr().port());
    run_until(&mut app, "the catalog", |_| {
        has_capability(&link, "ecs.snapshot.save")
    });

    app.add_module(Ping).unwrap();
    run_until(&mut app, "the new capability", |_| {
        has_capability(&link, "test.ping")
    });
}

#[test]
fn link_connects_once_the_bridge_starts_listening() {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut app = app_linked_to(port);
    for _ in 0..20 {
        app.update();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        app.invoke("agent_link.get", json!({})).unwrap()["connected"],
        false
    );

    let rt = Runtime::new().unwrap();
    let link = bind(&rt, port);
    run_until(&mut app, "the catalog", |_| {
        has_capability(&link, "ecs.snapshot.save")
    });
    let status: Value = app.invoke("agent_link.get", json!({})).unwrap();
    assert_eq!(status["connected"], true);
    assert_eq!(status["url"], format!("ws://127.0.0.1:{port}"));
}

#[test]
fn disabling_the_module_disconnects_from_the_bridge() {
    let rt = Runtime::new().unwrap();
    let link = bind(&rt, 0);
    let mut app = app_linked_to(link.local_addr().port());
    run_until(&mut app, "the catalog", |_| {
        has_capability(&link, "ecs.snapshot.save")
    });

    app.disable_module("luna.agent_link").unwrap();
    run_until(&mut app, "the disconnect", |_| link.catalog().is_none());
}

#[test]
fn agent_link_describes_its_capabilities() {
    // Nothing listens on port 1, so the example runs without a bridge.
    check_capabilities(|| app_linked_to(1), "luna.agent_link").unwrap();
}

#[test]
fn agent_link_follows_the_module_contract() {
    check_module(|| app_linked_to(1), "luna.agent_link").unwrap();
}

#[test]
fn the_agent_link_module_documents_everything_it_registers() {
    luna_app::testing::check_docs(|| app_linked_to(1), "luna.agent_link").unwrap();
}

#[test]
fn the_bridge_s_search_and_docs_come_from_the_engine_s_doc_store() {
    let rt = Runtime::new().unwrap();
    let link = bind(&rt, 0);
    let mut app = app_linked_to(link.local_addr().port());
    run_until(&mut app, "the catalog", |_| {
        has_capability(&link, "ecs.snapshot.save")
    });
    let bridge = std::sync::Arc::new(luna_mcp::server::Bridge::new(link));
    let mut call = |tool: &'static str, args: Value| {
        let b = bridge.clone();
        let task = rt.spawn(async move { b.call(tool, args).await.unwrap() });
        run_until(&mut app, tool, |_| task.is_finished());
        rt.block_on(task).unwrap()
    };

    let found = call("luna_search", json!({"query": "save registry snapshot"}));
    let hits = &found.structured_content.unwrap()["hits"];
    assert_eq!(hits[0]["id"], "ecs.snapshot.save");

    let found = call("luna_search", json!({"query": "hot reload", "kind": "doc"}));
    let hits = &found.structured_content.unwrap()["hits"];
    assert_eq!(hits[0]["id"], "doc:op.module.hot_reload");

    let read = call("luna_read_doc", json!({"id": "doc:op.module.hot_reload"}));
    let text = read.content[0].as_text().unwrap().text.clone();
    assert!(text.contains("`module.reload` (capability)"), "{text}");

    let described = call("luna_describe", json!({"id": "agent_link.get"}));
    assert_eq!(
        described.structured_content.unwrap()["module"],
        "luna.agent_link"
    );
}

#[test]
fn an_agent_s_script_list_has_interpreted_time_and_the_channel_s_copy_does_not() {
    // The timing is for agents and the developer; any system reads the channel, a script
    // module's among them.
    let rt = Runtime::new().unwrap();
    let link = bind(&rt, 0);
    let mut app = app_linked_to(link.local_addr().port());
    app.add_module(luna_script::ScriptHost).unwrap();
    let manifest = r#"{"module": {"name": "t.timed", "version": "0.1.0", "script": "main.js"}}"#;
    luna_script::load_files(&mut app, manifest, [("main.js", "")]).unwrap();
    run_until(&mut app, "the catalog", |_| {
        has_capability(&link, "script.list")
    });
    let channel = app.registry.channel_id(InvokeResult::NAME).unwrap();
    let mut cursor = app.registry.channel_cursor(channel);
    let bridge = link.clone();
    let call = rt.spawn(async move {
        bridge
            .invoke("script.list", json!({}))
            .await
            .map_err(|e| e.to_string())
    });
    run_until(&mut app, "the invoke", |_| call.is_finished());
    let replied = rt.block_on(call).unwrap().unwrap();
    assert!(
        replied["scripts"][0]["interpreted_ms"].is_number(),
        "{replied}"
    );
    let posted: Vec<_> = app
        .registry
        .read_events(&mut cursor)
        .unwrap()
        .map(|event| invoke_result(&event))
        .collect();
    let [(_, Ok(copy))] = &posted[..] else {
        panic!("one result on the channel: {posted:?}");
    };
    assert_eq!(copy["scripts"][0]["name"], "t.timed");
    assert!(copy["scripts"][0].get("interpreted_ms").is_none(), "{copy}");
}

#[test]
fn the_next_agent_invocation_reports_a_scene_reloaded_after_an_outside_edit() {
    let rt = Runtime::new().unwrap();
    let link = bind(&rt, 0);
    let mut app = app_linked_to(link.local_addr().port());
    let project = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("outside-scene-edit");
    let path = "scenes/arena.scene";
    let file = project.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let scene = "[scene]\nid = \"e4k62kd2pa\"\nTransform.translation = [1, 0, 0]\n";
    std::fs::write(&file, scene).unwrap();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_scene::AssetsModule::new(project.to_str().unwrap()))
        .unwrap();

    let loaded = luna_scene::load_path(&mut app.registry, path).unwrap();
    let scene_copy = app.invoke("scene.load", json!({ "path": path })).unwrap();
    let scene_copy = luna_ecs::Entity::from_bits(scene_copy["root"].as_u64().unwrap()).unwrap();
    assert_ne!(scene_copy, loaded);
    let settings = app.registry.find_singleton(luna_scene::ASSETS).unwrap();
    app.registry
        .get_mut::<luna_scene::AssetSettings>(settings)
        .unwrap()
        .watch_ms = 1;
    run_until(&mut app, "the catalog", |_| {
        has_capability(&link, "agent_link.get")
    });

    std::fs::write(&file, scene.replace("[1, 0, 0]", "[24, 0, 0]")).unwrap();
    run_until(&mut app, "the edited transform", |app| {
        app.registry
            .get::<luna_scene::Transform>(loaded)
            .is_some_and(|transform| transform.translation == [24.0, 0.0, 0.0])
    });

    let bridge = luna_mcp::server::Bridge::new(link);
    let task = rt.spawn(async move {
        bridge
            .call("luna_invoke", json!({"id": "agent_link.get", "args": {}}))
            .await
            .unwrap()
    });
    run_until(&mut app, "the agent's invocation", |_| task.is_finished());
    let response = rt.block_on(task).unwrap();
    assert_eq!(response.structured_content.unwrap()["connected"], true);
    let notices: Vec<_> = response
        .content
        .iter()
        .filter_map(|item| item.as_text())
        .filter(|item| item.text.contains(path))
        .collect();
    assert_eq!(notices.len(), 1, "{:?}", response.content);
    assert!(notices[0].text.contains("reload"), "{}", notices[0].text);
    assert_eq!(
        app.registry
            .get::<luna_scene::Transform>(scene_copy)
            .unwrap()
            .translation,
        [1.0, 0.0, 0.0],
    );
}

#[test]
fn the_agent_sees_outside_edits_after_its_own_saves_without_notices_for_its_saves() {
    let rt = Runtime::new().unwrap();
    let link = bind(&rt, 0);
    let mut app = app_linked_to(link.local_addr().port());
    let project = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("agent-scene-saves");
    std::fs::create_dir_all(&project).unwrap();
    let path = "arena.scene";
    let file = project.join(path);
    let scene = "[scene]\nid = \"e4k62kd2pa\"\nTransform.translation = [1, 0, 0]\n";
    std::fs::write(&file, scene).unwrap();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_scene::AssetsModule::new(project.to_str().unwrap()))
        .unwrap();
    app.add_module(luna_script::ScriptHost).unwrap();
    let settings = app.registry.find_singleton(luna_script::MODULE).unwrap();
    app.registry
        .get_mut::<luna_script::ScriptSettings>(settings)
        .unwrap()
        .eval = 1;
    let loaded = luna_scene::load_path(&mut app.registry, path).unwrap();
    let settings = app.registry.find_singleton(luna_scene::ASSETS).unwrap();
    app.registry
        .get_mut::<luna_scene::AssetSettings>(settings)
        .unwrap()
        .watch_ms = 1;
    run_until(&mut app, "the catalog", |_| {
        has_capability(&link, "script.eval")
    });

    let bridge = std::sync::Arc::new(luna_mcp::server::Bridge::new(link));
    let call = |app: &mut App, id: &str, args: Value| {
        let bridge = bridge.clone();
        let request = json!({"id": id, "args": args});
        let task = rt.spawn(async move { bridge.call("luna_invoke", request).await.unwrap() });
        run_until(app, id, |_| task.is_finished());
        let reply = rt.block_on(task).unwrap();
        assert_ne!(reply.is_error, Some(true), "{:?}", reply.content);
        reply
    };

    app.registry
        .get_mut::<luna_scene::Transform>(loaded)
        .unwrap()
        .translation = [8.0, 0.0, 0.0];
    let saved = call(
        &mut app,
        "scene.save",
        json!({"path": path, "root": loaded.to_bits()}),
    );
    assert_eq!(
        saved.structured_content.unwrap(),
        json!({"path": path, "id": "e4k62kd2pa"})
    );
    assert_eq!(saved.content.len(), 1, "{:?}", saved.content);
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .contains("[8, 0, 0]")
    );

    let nested = call(
        &mut app,
        "script.eval",
        json!({
            "code": "return luna.invoke('asset.save', args);",
            "args": { "path": path, "data": { "scene": { "Transform": { "translation": [17, 0, 0] } } } }
        }),
    );
    assert_eq!(nested.structured_content.unwrap()["value"]["path"], path);
    assert_eq!(nested.content.len(), 1, "{:?}", nested.content);
    let tree_at = |app: &App, x: f32| {
        app.registry
            .get::<luna_scene::Transform>(loaded)
            .unwrap()
            .translation
            == [x, 0.0, 0.0]
    };
    run_until(&mut app, "the agent's saved asset to load", |app| {
        tree_at(app, 17.0)
    });

    let read = call(
        &mut app,
        "script.eval",
        json!({
            "code": "return luna.registry.events('luna-app::ProjectFileChanged').len;"
        }),
    );
    assert_eq!(read.structured_content.unwrap()["value"], 0);
    assert_eq!(read.content.len(), 1, "{:?}", read.content);

    std::fs::write(&file, scene.replace("[1, 0, 0]", "[51, 0, 0]")).unwrap();
    run_until(&mut app, "the outside edit to load", |app| {
        tree_at(app, 51.0)
    });
    let outside = call(&mut app, "agent_link.get", json!({}));
    let text: Vec<_> = outside
        .content
        .iter()
        .filter_map(|block| block.as_text())
        .map(|block| block.text.as_str())
        .collect();
    assert_eq!(
        &text[1..],
        ["arena.scene changed on disk. The file was reloaded."]
    );
}

#[test]
fn the_agent_sees_which_editor_module_saved_a_file() {
    let rt = Runtime::new().unwrap();
    let link = bind(&rt, 0);
    let mut app = app_linked_to(link.local_addr().port());
    let project = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("editor-scene-save");
    std::fs::create_dir_all(&project).unwrap();
    let path = "arena.scene";
    let file = project.join(path);
    let scene = "[scene]\nid = \"e4k62kd2pa\"\nTransform.translation = [1, 0, 0]\n";
    std::fs::write(&file, scene).unwrap();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_scene::AssetsModule::new(project.to_str().unwrap()))
        .unwrap();
    app.add_module(luna_script::ScriptHost).unwrap();
    let loaded = luna_scene::load_path(&mut app.registry, path).unwrap();
    let settings = app.registry.find_singleton(luna_scene::ASSETS).unwrap();
    app.registry
        .get_mut::<luna_scene::AssetSettings>(settings)
        .unwrap()
        .watch_ms = 1;
    run_until(&mut app, "the catalog", |_| {
        has_capability(&link, "agent_link.get")
    });

    let manifest = r#"{"module": {"name": "test.editor", "version": "0.1.0", "script": "main.js", "tooling": true}}"#;
    let editor = r#"
        import { system } from "luna";
        let saved = false;
        export function load() {
          system({ name: "test.editor.save", readsAll: true, run(cx) {
            if (saved) return;
            saved = true;
            cx.invoke("asset.save", {
              path: "arena.scene", data: { scene: { Transform: { translation: [31, 0, 0] } } }
            });
          }});
        }
    "#;
    luna_script::load_files(&mut app, manifest, [("main.js", editor)]).unwrap();
    run_until(&mut app, "the editor's saved asset to load", |app| {
        app.registry
            .get::<luna_scene::Transform>(loaded)
            .unwrap()
            .translation
            == [31.0, 0.0, 0.0]
    });

    let bridge = luna_mcp::server::Bridge::new(link);
    let task = rt.spawn(async move {
        bridge
            .call("luna_invoke", json!({"id": "agent_link.get", "args": {}}))
            .await
            .unwrap()
    });
    run_until(&mut app, "the agent's invocation", |_| task.is_finished());
    let response = rt.block_on(task).unwrap();
    let text: Vec<_> = response
        .content
        .iter()
        .filter_map(|block| block.as_text())
        .map(|block| block.text.as_str())
        .collect();
    assert_eq!(&text[1..], ["arena.scene changed by test.editor."]);
}

#[cfg(unix)]
#[test]
fn an_agent_save_through_a_symlink_is_not_reported_as_a_disk_edit_of_its_target() {
    let rt = Runtime::new().unwrap();
    let link = bind(&rt, 0);
    let mut app = app_linked_to(link.local_addr().port());
    let project = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("agent-save-symlink");
    let _ = std::fs::remove_dir_all(&project);
    std::fs::create_dir_all(&project).unwrap();
    let scene = "[scene]\nid = \"e4k62kd2pa\"\nTransform.translation = [1, 0, 0]\n";
    std::fs::write(project.join("arena.scene"), scene).unwrap();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_scene::AssetsModule::new(project.to_str().unwrap()))
        .unwrap();
    let loaded = luna_scene::load_path(&mut app.registry, "arena.scene").unwrap();
    let settings = app.registry.find_singleton(luna_scene::ASSETS).unwrap();
    app.registry
        .get_mut::<luna_scene::AssetSettings>(settings)
        .unwrap()
        .watch_ms = 1;
    run_until(&mut app, "the catalog", |_| {
        has_capability(&link, "asset.save")
    });
    let alias = project.join("alias.scene");
    std::os::unix::fs::symlink("arena.scene", &alias).unwrap();

    let bridge = std::sync::Arc::new(luna_mcp::server::Bridge::new(link));
    let call = |app: &mut App, id: &str, args: Value| {
        let bridge = bridge.clone();
        let request = json!({ "id": id, "args": args });
        let task = rt.spawn(async move { bridge.call("luna_invoke", request).await.unwrap() });
        run_until(app, id, |_| task.is_finished());
        let reply = rt.block_on(task).unwrap();
        assert_ne!(reply.is_error, Some(true), "{:?}", reply.content);
        reply
    };
    let tree_at = |app: &App, x: f32| {
        app.registry
            .get::<luna_scene::Transform>(loaded)
            .unwrap()
            .translation
            == [x, 0.0, 0.0]
    };
    let save = call(
        &mut app,
        "asset.save",
        json!({
            "path": "alias.scene",
            "data": { "scene": { "Transform": { "translation": [31, 0, 0] } } }
        }),
    );
    assert_eq!(save.structured_content.unwrap()["path"], "alias.scene");
    assert!(alias.is_symlink());
    run_until(&mut app, "the saved target to reload", |app| {
        tree_at(app, 31.0)
    });
    let reply = call(&mut app, "agent_link.get", json!({}));
    assert_eq!(reply.content.len(), 1, "{:?}", reply.content);

    std::fs::write(&alias, scene.replace("[1, 0, 0]", "[56, 0, 0]")).unwrap();
    run_until(&mut app, "the outside edit to reload", |app| {
        tree_at(app, 56.0)
    });
    let reply = call(&mut app, "agent_link.get", json!({}));
    assert_eq!(
        reply.content[1].as_text().unwrap().text,
        "arena.scene changed on disk. The file was reloaded."
    );
}

#[test]
fn the_reply_reports_file_changes_from_its_frame_and_how_many_older_notices_were_lost() {
    struct SeveralChanges;
    impl Module for SeveralChanges {
        fn manifest(&self) -> ModuleManifest {
            ModuleManifest::new("test.changes", "0.1.0")
        }

        fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
            ctx.capability(
                CapabilityDesc::new("test.changes", Effects::Mutating),
                |app, _| {
                    for n in 0..130 {
                        let path = format!("scenes/{n}.scene");
                        luna_app::report_file_change(&mut app.registry, &path, "disk", Some(&path));
                    }
                    Ok(json!("saved"))
                },
            )
        }
    }

    let rt = Runtime::new().unwrap();
    let link = bind(&rt, 0);
    let mut app = app_linked_to(link.local_addr().port());
    app.add_module(SeveralChanges).unwrap();
    run_until(&mut app, "the catalog", |_| {
        has_capability(&link, "test.changes")
    });

    luna_app::report_file_change(
        &mut app.registry,
        "earlier.scene",
        "disk",
        Some("earlier.scene"),
    );
    app.update();

    let bridge = luna_mcp::server::Bridge::new(link);
    let task = rt.spawn(async move {
        bridge
            .call("luna_invoke", json!({"id": "test.changes", "args": {}}))
            .await
            .unwrap()
    });
    run_until(&mut app, "the agent's invocation", |_| task.is_finished());
    let response = rt.block_on(task).unwrap();
    let text: Vec<_> = response
        .content
        .iter()
        .filter_map(|block| block.as_text())
        .map(|block| block.text.as_str())
        .collect();
    assert_eq!(text.first().copied(), Some("\"saved\""));
    assert_eq!(
        text.get(1).copied(),
        Some("3 earlier project file change notices were dropped.")
    );
    assert_eq!(text.len(), 130);
    for (message, n) in text[2..].iter().zip(2..130) {
        assert_eq!(
            *message,
            format!("scenes/{n}.scene changed on disk. The file was reloaded.")
        );
    }
}

#[test]
fn the_platform_exit_reply_reaches_the_agent_in_the_last_frame() {
    let rt = Runtime::new().unwrap();
    let link = bind(&rt, 0);
    let mut app = app_linked_to(link.local_addr().port());
    app.add_module(luna_platform_module::PlatformModule)
        .unwrap();
    run_until(&mut app, "the catalog", |_| {
        has_capability(&link, "platform.exit")
    });

    let bridge = luna_mcp::server::Bridge::new(link);
    let task = rt.spawn(async move {
        bridge
            .call("luna_invoke", json!({ "id": "platform.exit", "args": {} }))
            .await
            .unwrap()
    });
    run_until(&mut app, "the exit request", |app| {
        luna_platform_module::exit_requested(&app.registry)
    });
    drop(app);
    let last = rt.block_on(async {
        tokio::time::timeout(Duration::from_secs(3), task)
            .await
            .unwrap()
            .unwrap()
    });
    assert_ne!(last.is_error, Some(true), "{:?}", last.content);
    assert_eq!(last.structured_content.unwrap(), json!({ "exiting": true }));
}
