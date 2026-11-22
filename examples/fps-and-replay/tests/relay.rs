#![cfg(not(target_arch = "wasm32"))]

use std::time::Duration;

use fps_and_replay::{RelayStatus, relay_app};
use luna::luna_platform::{InputEvent, KeyInput, parse_key, parse_key_code};
use luna::luna_renderer::{Backend, RendererConfig, Target};
use luna::luna_scene::Transform;
use luna::{App, PlatformFrame, Time};

struct Game {
    app: App,
    time: Time,
    now: luna::luna_platform::Instant,
}

impl Game {
    fn open() -> Self {
        let app = relay_app(RendererConfig {
            backend: Backend::Null,
            target: Target::Offscreen {
                width: 960,
                height: 540,
            },
            ..RendererConfig::default()
        })
        .unwrap();
        let now = luna::luna_platform::Instant::now();
        let mut game = Self {
            app,
            time: Time::new(now),
            now,
        };
        game.frame();
        game
    }

    fn frame(&mut self) {
        self.frame_with(vec![]);
    }

    fn frame_with(&mut self, events: Vec<InputEvent>) {
        self.frame_after(16_667, events);
    }

    fn frame_after(&mut self, micros: u64, events: Vec<InputEvent>) {
        self.now += Duration::from_micros(micros);
        self.time.tick(self.now);
        luna::step(
            &mut self.app,
            PlatformFrame {
                events,
                time: self.time,
            },
        );
    }

    fn key(&mut self, key: &str, pressed: bool) {
        self.key_as(key, key.strip_prefix("Key").unwrap_or(key), pressed);
    }

    fn key_as(&mut self, code: &str, key: &str, pressed: bool) {
        self.frame_with(vec![InputEvent::Key(KeyInput {
            code: Some(parse_key_code(code).unwrap()),
            key: parse_key(key).unwrap(),
            text: None,
            pressed,
            repeat: false,
            modifiers: Default::default(),
        })]);
    }

    fn tap(&mut self, key: &str) {
        self.key(key, true);
        self.key(key, false);
    }

    fn status(&self) -> RelayStatus {
        let world = &self.app.registry;
        *world
            .get::<RelayStatus>(world.find_singleton("relay").unwrap())
            .unwrap()
    }

    fn camera(&self) -> Transform {
        *self
            .app
            .registry
            .get::<Transform>(self.status().camera.unwrap())
            .unwrap()
    }
}

#[test]
fn an_elimination_replays_every_view_at_the_same_time_and_can_restart() {
    let mut game = Game::open();
    assert_eq!(game.status().remaining, 12);
    assert_eq!(game.status().health, 300);
    let spawn = game.camera().translation;
    for _ in 0..20 {
        game.frame();
    }
    assert_eq!(game.status().elapsed, 0);

    game.tap("Enter");
    for _ in 0..3_600 {
        if game.status().mode == RelayStatus::REVIEW {
            break;
        }
        game.frame();
    }
    let death = game.status();
    assert_eq!(death.mode, RelayStatus::REVIEW);
    assert_eq!(death.health, 0);
    assert_ne!(death.view, 0);
    assert!(death.replay_length > 120);
    game.tap("Space");
    let paused = game.status().replay_frame;
    let mut cameras = Vec::new();
    for _ in 0..14 {
        cameras.push(game.camera().translation);
        game.tap("Tab");
        assert_eq!(game.status().replay_frame, paused);
    }
    cameras.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[2].total_cmp(&b[2])));
    cameras.dedup();
    assert_eq!(cameras.len(), 14);
    game.tap("ArrowRight");
    assert!(game.status().replay_frame > paused);
    game.tap("Enter");
    assert_eq!(game.status().mode, RelayStatus::READY);
    assert_eq!(game.status().health, 300);
    assert_eq!(game.status().remaining, 12);
    assert_eq!(game.status().replay_length, 0);
    assert_eq!(game.camera().translation, spawn);
}

#[test]
fn arena_moves_jumps_and_reloads_through_platform_actions() {
    let mut game = Game::open();
    game.tap("Enter");
    let start = game.camera().translation;
    game.key("KeyW", true);
    for _ in 0..29 {
        game.frame();
    }
    game.key("KeyW", false);
    assert!(game.camera().translation[2] < start[2] - 2.0);

    game.tap("Space");
    for _ in 0..12 {
        game.frame();
    }
    assert!(game.camera().translation[1] > start[1] + 0.35);

    game.tap("KeyF");
    let fired = game.status().ammo;
    assert!(fired < RelayStatus::MAGAZINE);
    game.tap("KeyR");
    for _ in 0..120 {
        game.frame();
    }
    assert_eq!(game.status().ammo, RelayStatus::MAGAZINE);
}

#[test]
fn at_a_144_hz_display_the_view_moves_and_turns_every_frame() {
    let mut game = Game::open();
    game.tap("Enter");
    game.key("KeyW", true);
    game.key("ArrowRight", true);
    let mut last = game.camera();
    for frame in 0..48 {
        game.frame_after(6_944, vec![]);
        let camera = game.camera();
        let moved = glam::Vec3::from_array(camera.translation)
            .distance(glam::Vec3::from_array(last.translation));
        // 7 m/s over one 144 Hz frame is 0.049 m; a whole 60 Hz step at once is 0.117 m.
        assert!(
            moved > 0.01 && moved < 0.09,
            "frame {frame} moved the view {moved:.3} m"
        );
        assert_ne!(camera.rotation, last.rotation, "frame {frame} kept the aim");
        last = camera;
    }
}

#[test]
fn the_operator_can_walk_up_to_the_west_coolant_gallery() {
    let mut game = Game::open();
    game.tap("Enter");
    game.key("KeyW", true);
    while game.camera().translation[2] > 14.6 {
        game.frame();
        assert!(game.status().elapsed < 90);
    }
    game.key("KeyW", false);
    game.key("KeyA", true);
    for _ in 0..235 {
        if game.camera().translation[0] <= -22.0 {
            break;
        }
        game.frame();
    }
    game.key("KeyA", false);
    let [x, y, z] = game.camera().translation;
    assert!(
        game.status().mode == RelayStatus::PLAY && x <= -22.0 && y > 4.2,
        "operator at {x:.2}, {y:.2}, {z:.2}"
    );
}

#[test]
fn disabling_all_three_squads_wakes_the_warden_and_defeating_it_clears_the_round() {
    use fps_and_replay::Combatant;
    use luna::Entity;

    let mut game = Game::open();
    let actors = {
        let world = &mut game.app.registry;
        let mut roster = Vec::new();
        world
            .query::<(Entity, &Combatant)>()
            .for_each(world, |(e, actor)| roster.push((actor.slot, e)));
        roster.sort_unstable_by_key(|(slot, _)| *slot);
        roster.into_iter().map(|(_, e)| e).collect::<Vec<_>>()
    };
    assert_eq!(actors.len(), 14);
    let boss = actors[13];
    assert!(!game.app.registry.get::<Combatant>(boss).unwrap().active);
    game.tap("Enter");
    game.key("KeyF", true);
    for slot in 1..=13 {
        for _ in 0..260 {
            // Incident geometry is held constant while each archetype crosses the firing line.
            for (i, &e) in actors.iter().enumerate().skip(1) {
                let position = if i == slot {
                    if i == 13 {
                        [0.0, 1.22, 1.0]
                    } else {
                        [0.0, 0.86, 13.0]
                    }
                } else {
                    [32.0, 0.86, -22.0 + i as f32 * 2.0]
                };
                game.app
                    .registry
                    .get_mut::<Transform>(e)
                    .unwrap()
                    .translation = position;
            }
            game.frame();
            if game
                .app
                .registry
                .get::<Combatant>(actors[slot])
                .unwrap()
                .health
                == 0
            {
                break;
            }
        }
        assert_eq!(
            game.app
                .registry
                .get::<Combatant>(actors[slot])
                .unwrap()
                .health,
            0,
            "slot {slot}"
        );
        if slot == 1 {
            assert_eq!(game.status().health, 300);
        }
        if slot == 12 {
            assert!(game.app.registry.get::<Combatant>(boss).unwrap().active);
        }
    }
    assert_eq!(game.status().mode, RelayStatus::CLEAR);
}

#[test]
fn the_systems_deck_runs_the_engine_demos_without_starting_the_round() {
    let mut game = Game::open();
    game.tap("F1");
    assert_eq!(game.status().mode, RelayStatus::SYSTEMS);
    assert_eq!(game.status().elapsed, 0);
    assert!(game.camera().translation[0] > 36.0);
    let physics = luna_physics_module::physics_of(&game.app.registry).unwrap();
    let before = physics.steps();
    drop(physics);
    for _ in 0..24 {
        game.frame();
    }
    let physics = luna_physics_module::physics_of(&game.app.registry).unwrap();
    assert!(physics.steps() > before);
    drop(physics);
    game.tap("Escape");
    assert_eq!(game.status().mode, RelayStatus::READY);
    assert_eq!(game.status().health, 300);
}

#[test]
fn the_script_director_applies_combat_rules_at_startup() {
    let game = Game::open();
    let director = game.app.module("relay.director").unwrap();
    assert_eq!(director.state, luna::luna_app::ModuleState::Enabled);
    let world = &game.app.registry;
    let relay = world.find_singleton("relay").unwrap();
    let rules = world.get::<fps_and_replay::RelayRules>(relay).unwrap();
    assert_eq!(rules.pulse_damage, 24);
    assert_eq!(rules.shield_recovery, 18);
}

#[test]
fn keypad_enter_deploys_and_resumes() {
    let mut game = Game::open();
    for _ in 0..2 {
        game.key_as("NumpadEnter", "Enter", true);
        game.key_as("NumpadEnter", "Enter", false);
        game.frame();
        assert_eq!(game.status().mode, RelayStatus::PLAY);
        game.tap("Escape");
        assert_eq!(game.status().mode, RelayStatus::PAUSED);
    }
}

#[test]
fn tab_and_space_activate_the_focused_briefing_button() {
    let mut game = Game::open();
    luna::luna_ui::set_screen_size(&mut game.app.registry, [960.0, 540.0], 1.0);
    game.frame();

    game.tap("Tab");
    game.tap("Tab");
    game.tap("Space");
    game.frame();

    assert_eq!(game.status().mode, RelayStatus::SYSTEMS);
}
