//! Runs the example projects through their normal loader and the UI input capabilities.

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};
use std::time::Duration;

use luna::{App, Entity, PlatformFrame, Project, Time, luna_app, luna_platform, luna_ui};
use serde_json::{Value, json};

const GAMES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/games");

fn project_path(game: &str) -> std::path::PathBuf {
    Path::new(GAMES).join(game).join("luna.project")
}

struct Game {
    app: App,
    now: luna_platform::Instant,
    time: Time,
}

impl Game {
    fn open(game: &str) -> Self {
        let mut game = Self::from_project(&project_path(game));
        for _ in 0..3 {
            game.frame(0);
        }
        game
    }

    fn from_project(path: &Path) -> Self {
        let app = Project::open(path).unwrap().app(&[]).unwrap();
        let now = luna_platform::Instant::now();
        let mut game = Self {
            app,
            now,
            time: Time::new(now),
        };
        luna_ui::set_screen_size(&mut game.app.registry, [840.0, 560.0], 1.0);
        game
    }

    fn frame(&mut self, ms: u64) {
        self.now += Duration::from_millis(ms);
        self.time.tick(self.now);
        luna::step(
            &mut self.app,
            PlatformFrame {
                events: vec![],
                time: self.time,
            },
        );
    }

    fn text(&mut self, text: &str) -> Value {
        let matches = self.app.invoke("ui.find", json!({ "text": text })).unwrap();
        matches["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| node["text"] == text)
            .unwrap_or_else(|| panic!("missing UI text {text:?}: {matches}"))
            .clone()
    }

    fn click(&mut self, text: &str) {
        let entity = self.text(text)["entity"].as_u64().unwrap();
        self.click_entity(entity);
    }

    fn click_entity(&mut self, entity: u64) {
        self.app
            .invoke("ui.input.click", json!({ "entity": entity }))
            .unwrap();
        self.frame(0);
        self.frame(0);
    }
}

#[test]
fn orchard_penalizes_empty_belts_and_a_winning_round_can_restart() {
    let mut game = Game::open("orchard");
    game.text("Orchard Sort");
    game.text("Apple on belt");
    game.text("Score 0 / 5");
    game.click("Sort pears");
    game.text("Score -1 / 5");
    game.text("Empty belt. −1 point.");

    for (score, (fruit, button)) in [
        ("Apple", "Sort apples"),
        ("Pear", "Sort pears"),
        ("Plum", "Sort plums"),
    ]
    .into_iter()
    .cycle()
    .take(6)
    .enumerate()
    {
        game.text(&format!("{fruit} on belt"));
        game.click(button);
        game.text(&format!("Score {score} / 5"));
        game.frame(3_000);
    }
    game.text("You win! Orchard sorted.");
    game.click("Sort apples");
    game.text("Score 5 / 5");
    game.click("Restart");
    game.text("Score 0 / 5");
    game.text("Apple on belt");
    game.click("Sort apples");
    game.text("Score 1 / 5");
}

fn tiles(app: &mut App) -> Vec<(Entity, String)> {
    let tree = luna_ui::a11y::tree(&mut app.registry);
    (1..=9)
        .map(|tile| {
            let name = format!("Rotate tile {tile} clockwise");
            let (id, node) = tree
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some(&name))
                .unwrap_or_else(|| panic!("missing accessible tile {tile}"));
            (
                luna_ui::a11y::entity_of(*id).unwrap(),
                node.value().unwrap().to_owned(),
            )
        })
        .collect()
}

#[test]
fn rainroot_reports_the_leak_and_can_water_the_garden_and_reset_after_resize() {
    let mut game = Game::open("rainroot");
    game.text("Rainroot");
    game.text("Ready for rain");
    let start = tiles(&mut game.app);
    game.click("Test flow");
    game.text("Flow blocked");
    game.text("The first pipe misses the inlet.");

    luna_ui::set_screen_size(&mut game.app.registry, [640.0, 440.0], 1.0);
    game.frame(0);
    game.click_entity(start[0].0.to_bits());
    game.click("Test flow");
    game.text("The next pipe has no matching opening.");
    for tile in [2, 3, 3, 5, 6, 6, 6, 7, 9] {
        game.click_entity(start[tile - 1].0.to_bits());
    }
    game.click("Test flow");
    game.text("Garden watered");
    game.click("Reset");
    game.text("Ready for rain");
    assert_eq!(tiles(&mut game.app), start);
}

#[test]
fn canal_inspector_edits_and_undoes_the_boats_travel_time() {
    let mut game = Game::open("canal");
    let selected = |app: &mut App| {
        app.invoke("canal.waypoint.selected", json!({})).unwrap()["waypoint"].clone()
    };
    assert!(selected(&mut game.app).is_null());
    game.click("North dock  main.scene");
    let north = selected(&mut game.app)["entity"].as_u64().unwrap();
    let sample = |app: &mut App| {
        app.invoke(
            "canal.route.sample",
            json!({ "start": north, "elapsed_seconds": 6 }),
        )
        .unwrap()
    };
    let before = sample(&mut game.app);
    assert_eq!(before["arrival_seconds"], 8);
    assert_eq!(before["position"], json!([1.5, 0, 0]));

    game.click("River bend  main.scene");
    let leg = selected(&mut game.app);
    assert_eq!(leg["from"], "River bend");
    assert_eq!(leg["to"], "South dock");
    assert_eq!(leg["travel_seconds"], 4);
    game.text("travel_seconds (s)");
    game.click("4");
    game.app
        .invoke(
            "platform.input.simulate",
            json!({ "events": [
                { "type": "key", "code": "KeyA", "key": "a", "modifiers": { "ctrl": true } },
                { "type": "text", "text": "8" },
                { "type": "key", "code": "Enter", "key": "Enter" },
            ] }),
        )
        .unwrap();
    game.frame(0);
    game.frame(0);

    assert_eq!(selected(&mut game.app)["travel_seconds"], 8);
    let after = sample(&mut game.app);
    assert_eq!(after["arrival_seconds"], 12);
    assert_eq!(after["position"], json!([1.25, 0, 0]));

    game.click("Undo");
    assert_eq!(selected(&mut game.app)["travel_seconds"], 4);
    assert_eq!(sample(&mut game.app), before);
}

fn canal_copy(name: &str) -> (Game, PathBuf) {
    let source = Path::new(GAMES).join("canal");
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&root);
    for file in [
        "main.scene",
        "route/luna.module",
        "route/route.js",
        "waypoint-tool/luna.module",
        "waypoint-tool/waypoint-tool.js",
    ] {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::copy(source.join(file), path).unwrap();
    }
    let editor = source.join("../../../crates/luna-editor");
    let project = std::fs::read_to_string(source.join("luna.project"))
        .unwrap()
        .replace(
            "\"../../../crates/luna-editor\"",
            &json!(editor).to_string(),
        );
    let path = root.join("luna.project");
    std::fs::write(&path, project).unwrap();
    (Game::from_project(&path), root.join("main.scene"))
}

fn queue_recorded_action(app: &mut App, entry: &Value) {
    let id = entry["id"].as_str().unwrap();
    let args = entry["args"].clone();
    match entry["origin"].as_str() {
        Some(origin) => luna_app::invoke_async_from(&mut app.registry, id, args, origin),
        None => luna_app::invoke_async(&mut app.registry, id, args),
    }
    .unwrap();
}

#[test]
fn canal_replays_the_selected_waypoint_tool_edit_and_undo() {
    const TOOL: &str = "canal.waypoint_tool";
    const EDITOR: &str = "luna.editor";
    let (mut live, live_scene) = canal_copy("canal-record");
    let (mut replay, replay_scene) = canal_copy("canal-replay");
    let before = std::fs::read_to_string(&live_scene).unwrap();
    let after = before.replace(
        "next = \"&South dock\", travel_seconds = 4",
        "next = \"&South dock\", travel_seconds = 9.1",
    );
    let update = luna_app::testing::system_id(&replay.app, "luna.editor.update").unwrap();
    assert!(replay.app.remove_system(update));
    replay.app.disable_module(TOOL).unwrap();
    let mut replayed = 0;
    let mut advance = |live: &mut Game, replay: &mut Game| {
        live.frame(0);
        let log = live
            .app
            .invoke("editor.actions", json!({ "offset": replayed }))
            .unwrap();
        assert!(log["next"].is_null());
        let entries = log["actions"].as_array().unwrap();
        for entry in entries {
            queue_recorded_action(&mut replay.app, entry);
        }
        replayed += entries.len();
        replay.frame(0);
    };
    let click = |live: &mut Game, replay: &mut Game, text| {
        let entity = live.text(text)["entity"].as_u64().unwrap();
        for game in [live, replay] {
            game.app
                .invoke("ui.input.click", json!({ "entity": entity }))
                .unwrap();
        }
    };
    for _ in 0..3 {
        advance(&mut live, &mut replay);
    }
    click(&mut live, &mut replay, "River bend  main.scene");
    for _ in 0..2 {
        advance(&mut live, &mut replay);
    }
    let leg = live
        .app
        .invoke("canal.waypoint.selected", json!({}))
        .unwrap();
    assert_eq!(leg["waypoint"]["from"], "River bend");
    assert_eq!(leg["waypoint"]["travel_seconds"], 4);
    assert!(matches!(
        live.app
            .invoke("canal.waypoint.tune", json!({ "travel_seconds": "9" })),
        Err(luna_app::CapError::InvalidArgs(_))
    ));
    click(&mut live, &mut replay, "4");
    for game in [&mut live, &mut replay] {
        game.app
            .invoke(
                "platform.input.simulate",
                json!({ "events": [
                    { "type": "key", "code": "KeyA", "key": "a", "modifiers": { "ctrl": true } },
                    { "type": "text", "text": "8" },
                    { "type": "key", "code": "Enter", "key": "Enter" },
                ] }),
            )
            .unwrap();
    }
    advance(&mut live, &mut replay);
    assert_eq!(
        live.app
            .invoke("canal.waypoint.selected", json!({}))
            .unwrap()["waypoint"]["travel_seconds"],
        8
    );
    assert!(matches!(
        live.app
            .invoke("canal.waypoint.tune", json!({ "travel_seconds": 9 })),
        Err(luna_app::CapError::Conflict(_))
    ));
    assert_eq!(std::fs::read_to_string(&live_scene).unwrap(), before);
    advance(&mut live, &mut replay);
    click(&mut live, &mut replay, "Undo");
    for _ in 0..2 {
        advance(&mut live, &mut replay);
    }
    luna_app::invoke_async_from(
        &mut live.app.registry,
        "canal.waypoint.tune",
        json!({ "travel_seconds": 9.1 }),
        TOOL,
    )
    .unwrap();
    advance(&mut live, &mut replay);
    assert_eq!(std::fs::read_to_string(&live_scene).unwrap(), after);
    let log = live.app.invoke("editor.actions", json!({})).unwrap();
    let entries = log["actions"].as_array().unwrap();
    let submitted = entries
        .iter()
        .find(|entry| entry["source"] == TOOL && entry["status"].is_null())
        .unwrap();
    let refused = entries
        .iter()
        .find(|entry| entry["source"] == TOOL && entry["status"].is_number())
        .unwrap();
    assert_eq!(refused.get("origin"), Some(&Value::Null));
    assert_eq!(submitted["id"], "script.eval");
    assert_eq!(submitted["origin"], TOOL);
    assert_eq!(
        submitted["args"]["args"]["entity"],
        leg["waypoint"]["entity"]
    );
    assert_eq!(
        submitted["args"]["args"]["travel_seconds"].as_f64(),
        Some(f64::from(9.1_f32))
    );
    assert_eq!(
        submitted["inverses"][0]["args"]["args"]["travel_seconds"],
        4
    );
    live.app.disable_module(TOOL).unwrap();
    for _ in 0..2 {
        advance(&mut live, &mut replay);
    }
    assert_eq!(std::fs::read_to_string(&replay_scene).unwrap(), after);
    assert!(live.app.registry.snapshot(false) == replay.app.registry.snapshot(false));

    click(&mut live, &mut replay, "Undo");
    for _ in 0..2 {
        advance(&mut live, &mut replay);
    }
    for path in [live_scene, replay_scene] {
        assert_eq!(std::fs::read_to_string(path).unwrap(), before);
    }
    assert!(live.app.registry.snapshot(false) == replay.app.registry.snapshot(false));
    let log = live.app.invoke("editor.actions", json!({})).unwrap();
    let undo = log["actions"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|entry| entry["source"] == TOOL)
        .unwrap();
    assert_eq!(undo["origin"], EDITOR);
    assert_eq!(undo["args"], submitted["inverses"][0]["args"]);
}

#[test]
fn canal_replays_the_waypoint_tool_and_public_undo_from_the_log_alone() {
    const TOOL: &str = "canal.waypoint_tool";
    const EDITOR: &str = "luna.editor";
    let (mut live, live_scene) = canal_copy("canal-log-record");
    let (mut replay, replay_scene) = canal_copy("canal-log-replay");
    let before = std::fs::read_to_string(&live_scene).unwrap();
    let after = before.replace(
        "next = \"&South dock\", travel_seconds = 4",
        "next = \"&South dock\", travel_seconds = 9.1",
    );
    for game in [&mut live, &mut replay] {
        for _ in 0..3 {
            game.frame(0);
        }
        game.click("River bend  main.scene");
    }
    let update = luna_app::testing::system_id(&replay.app, "luna.editor.update").unwrap();
    assert!(replay.app.remove_system(update));
    replay.app.disable_module(TOOL).unwrap();
    let mut offset = live
        .app
        .invoke("editor.actions", json!({ "limit": 0 }))
        .unwrap()["total"]
        .as_u64()
        .unwrap();

    for (id, args, expected, origin) in [
        (
            "canal.waypoint.tune",
            json!({ "travel_seconds": 9.1 }),
            after,
            TOOL,
        ),
        ("editor.action.undo", json!({}), before, EDITOR),
    ] {
        luna_app::invoke_async_from(&mut live.app.registry, id, args, origin).unwrap();
        for frame in 0..3 {
            live.frame(0);
            if frame == 0 && id == "canal.waypoint.tune" {
                live.app.disable_module(TOOL).unwrap();
            }
        }
        let log = live
            .app
            .invoke("editor.actions", json!({ "offset": offset }))
            .unwrap();
        assert!(log["next"].is_null());
        let entries = log["actions"].as_array().unwrap();
        offset += entries.len() as u64;
        let mut entries = entries.iter().peekable();
        while replay.time.frame < live.time.frame {
            let current = (replay.time.frame + 1).to_string();
            while entries
                .peek()
                .is_some_and(|entry| entry["frame"] == current)
            {
                queue_recorded_action(&mut replay.app, entries.next().unwrap());
            }
            replay.frame(0);
        }
        assert!(
            entries.next().is_none(),
            "the log names each frame it ran in"
        );
        assert_eq!(std::fs::read_to_string(&live_scene).unwrap(), expected);
        assert_eq!(std::fs::read_to_string(&replay_scene).unwrap(), expected);
        assert!(live.app.registry.snapshot(false) == replay.app.registry.snapshot(false));
    }
}
