//! The demo App's capability catalog: agents work through `script.eval`, and the catalog holds
//! only what eval reaches through `luna.invoke`.

use luna::App;
use luna::luna_renderer::{Backend, RendererConfig, Target};
use serde_json::json;

/// What stays in the catalog. Eval reaches each of these through `luna.invoke`.
const KEEP: &[&str] = &[
    // Scripting, the docs and the module set.
    "script.eval",
    "script.describe",
    "script.load",
    "script.list",
    "docs.search",
    "docs.get",
    "module.list",
    "module.load",
    "module.reload",
    "module.enable",
    "module.disable",
    // Readbacks, simulated input and the links out of the engine.
    "ui.screenshot",
    "render.screenshot",
    "physics_hair.get",
    "platform.input.simulate",
    "platform.drop.simulate",
    "ui.input.click",
    "agent_link.get",
    "docs_http.get",
    // What the Registry does not hold: the schedule, reflection, a frame's render graph, layout
    // reasons, the text bound UI shows and the counters of a module's own work.
    "schedule.list",
    "ecs.component.list",
    "ecs.symbol.list",
    "render.frame.describe",
    "render.stats",
    "ui.layout.explain",
    "ui.find",
    "ui.stats",
    "resource.stats",
    "asset.stats",
    "physics.stats",
    // The whole Registry or a module's whole state, and running fixed steps.
    "ecs.snapshot.save",
    "ecs.snapshot.restore",
    "physics.state.save",
    "physics.state.restore",
    "physics.step",
    // Files and formats: importing sources, the project's files, scene text through the blob
    // codecs.
    "asset.import",
    "asset.list",
    "asset.get",
    "asset.save",
    "asset.check",
    "asset.move",
    "asset.remove",
    "asset.create",
    "asset.pack",
    "scene.load",
    "scene.save",
    // Translations: the tables' checks, what a language lacks, and the language shown.
    "i18n.check",
    "i18n.missing.list",
    "i18n.language.set",
    // The window and the operating system.
    "platform.get",
    "platform.input.get",
    "platform.clipboard.get",
    "platform.clipboard.set",
    "platform.copy_text.set",
    "platform.cursor.set",
    "platform.cursor_image.set",
    "platform.ime.get",
    "platform.ime.set",
    "platform.virtual_keyboard.set",
    "platform.uri.open",
    "platform.title.set",
    "platform.exit",
    // Builders that make an object from a preset, and verbs that act on the simulation's
    // copy of an object.
    "physics.soft.create",
    "physics.ragdoll.create",
    "physics.vehicle.create",
    "physics.ragdoll.enable",
    "physics.ragdoll_pose.set",
    // The example counter script module, which the project loads from its module directory.
    "counter_js.gain.get",
    "counter_js.gain.set",
    "counter_js.spawn",
];

/// The demo App, whose project turns eval on.
fn with_eval() -> App {
    let app = luna_demo::app(RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 48,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    });
    let host = app
        .registry
        .find_singleton(luna::luna_script::MODULE)
        .unwrap();
    let settings = app.registry.get::<luna::luna_script::ScriptSettings>(host);
    assert_eq!(settings.unwrap().eval, 1);
    app
}

/// The demo App as the demo runs it: eval on, the agent link (to a port nothing listens on) and
/// the docs server.
fn demo() -> App {
    let mut app = with_eval();
    app.add_module(luna::AgentLink { port: 1 }).unwrap();
    app.add_module(luna_docs_http::DocsHttp { port: 0 })
        .unwrap();
    app
}

/// The demo after a frame and a fixed step, as agents find it: the UI laid out, the physics
/// simulation holding the scene's bodies.
fn running() -> App {
    let mut app = with_eval();
    app.update();
    app.run_fixed(1);
    app
}

#[test]
fn the_catalog_holds_only_the_keep_list() {
    let app = demo();
    let mut ids: Vec<&str> = app
        .capabilities()
        .iter()
        .map(|(_, d)| d.id.as_str())
        .collect();
    ids.sort_unstable();
    let mut keep = KEEP.to_vec();
    keep.sort_unstable();
    assert_eq!(ids, keep);
}

#[test]
fn every_eval_example_runs_on_the_demo() {
    let mut app = demo();
    let listed = app.invoke("docs.search", json!({ "query": "" })).unwrap();
    // Entries of modules that are not loaded, found through their contract files, run nowhere
    // here.
    let ids: Vec<String> = (listed["hits"].as_array().unwrap().iter())
        .filter(|h| h["enabled"] == true)
        .map(|h| h["id"].as_str().unwrap().to_string())
        .collect();
    let mut problems = Vec::new();
    let mut ran = 0;
    for id in &ids {
        let got = app.invoke("docs.get", json!({ "id": id })).unwrap();
        let examples = got["entry"]["examples"].as_array().cloned();
        for x in examples
            .into_iter()
            .flatten()
            .filter(|x| x["lang"] == "eval")
        {
            ran += 1;
            let code = x["code"].as_str().unwrap();
            if let Err(e) = running().invoke("script.eval", json!({ "code": code })) {
                problems.push(format!("{id}: the eval example fails: {e}"));
            }
        }
    }
    assert!(ran > 50, "only {ran} eval examples");
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
