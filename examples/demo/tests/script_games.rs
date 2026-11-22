//! Runs the example projects through their normal loader and the UI input capabilities.

#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;
use std::time::Duration;

use luna::{App, Entity, PlatformFrame, Project, Time, luna_platform, luna_ui};
use serde_json::{Value, json};

const GAMES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/games");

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
        let app = Project::open(project_path(game)).unwrap().app(&[]).unwrap();
        let now = luna_platform::Instant::now();
        let mut game = Self {
            app,
            now,
            time: Time::new(now),
        };
        luna_ui::set_screen_size(&mut game.app.registry, [840.0, 560.0], 1.0);
        for _ in 0..3 {
            game.frame(0);
        }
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
