//! The demo App's capability catalog while agents move to `script.eval`: every capability either
//! stays, being on the keep list, or is deprecated in favour of eval code its doc entry shows.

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
    // What the World does not hold: the schedule, reflection, a frame's render graph, layout
    // reasons and the counters of a module's own work.
    "schedule.list",
    "ecs.component.list",
    "ecs.symbol.list",
    "render.frame.describe",
    "render.stats",
    "ui.layout.explain",
    "ui.stats",
    "physics.stats",
    // The whole World or a module's whole state, and running fixed steps.
    "ecs.snapshot.save",
    "ecs.snapshot.restore",
    "physics.state.save",
    "physics.state.restore",
    "physics.step",
    // Files and formats: importing sources, JSON scenes through the blob codecs.
    "asset.import",
    "scene.load",
    "scene.save",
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
    // Settings the physics module keeps outside the World.
    "physics.gravity.set",
    "physics.settings.set",
    "physics.pause",
    "physics.debug_draw.set",
    "physics.group_filter.create",
];

/// The demo App with eval on, as the demo runs it.
fn demo() -> App {
    let mut app = luna_demo::app(RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 48,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    });
    let host = app.world.find_singleton(luna::luna_script::MODULE).unwrap();
    let settings = app.world.get_mut::<luna::luna_script::ScriptSettings>(host);
    settings.unwrap().eval = 1;
    app
}

/// The demo after a frame and a fixed step, as agents find it: the UI laid out, the physics
/// simulation holding the scene's bodies.
fn running() -> App {
    let mut app = demo();
    app.update();
    app.run_fixed(1);
    app
}

#[test]
fn every_kept_capability_is_on_the_keep_list() {
    let app = demo();
    let caps = app.capabilities().iter().map(|(_, d)| d);
    let kept: Vec<&str> = caps
        .filter(|d| d.deprecated.is_none() && !KEEP.contains(&d.id.as_str()))
        .map(|d| d.id.as_str())
        .collect();
    assert!(kept.is_empty(), "neither kept nor deprecated: {kept:?}");
}

#[test]
fn every_deprecated_capability_has_a_running_eval_example() {
    let mut app = demo();
    let deprecated: Vec<(String, String)> = app
        .capabilities()
        .iter()
        .filter_map(|(_, d)| Some((d.id.clone(), d.deprecated.clone()?)))
        .collect();
    assert!(!deprecated.is_empty());
    let mut problems = Vec::new();
    for (id, why) in &deprecated {
        if KEEP.contains(&id.as_str()) {
            problems.push(format!("{id} is on the keep list"));
        }
        if !why.contains("script.eval") {
            problems.push(format!(
                "{id}: `deprecated` names no script.eval code: {why}"
            ));
        }
        let got = app.invoke("docs.get", json!({ "id": id })).unwrap();
        let examples = got["entry"]["examples"].as_array().cloned();
        let evals: Vec<String> = (examples.into_iter().flatten())
            .filter(|x| x["lang"] == "eval")
            .map(|x| x["code"].as_str().unwrap().to_string())
            .collect();
        if evals.is_empty() {
            problems.push(format!("{id} has no eval example"));
        }
        for code in evals {
            if let Err(e) = running().invoke("script.eval", json!({ "code": code })) {
                problems.push(format!("{id}: the eval example fails: {e}"));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
