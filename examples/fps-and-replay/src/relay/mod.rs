mod hud;
mod match_play;
mod scene;

use std::sync::{Arc, Mutex};

use glam::Vec2;
use luna::luna_ecs::{Component, EventCursor, FixedTime, component};
use luna::luna_platform_module::{
    self as platform, Action, INPUT_FOCUS_LOST, INPUT_KEY, INPUT_MOUSE_BUTTON,
    INPUT_POINTER_MOTION, INPUT_PRESSED, INPUT_REPEAT, INPUT_WINDOW, InputEvent,
};
use luna::{
    App, Entity, Module, ModuleContext, ModuleError, ModuleManifest, Registry, Stage, SystemDesc,
};
use luna_physics_module::{LABELS, PHYSICS, PhysicsSettings};
use serde_json::json;

use hud::{Command, Hud};
use match_play::{BOSS, Kind, Match, ROSTER};
use scene::Scene;

const ACTIONS: [&str; 12] = [
    "move_forward",
    "move_back",
    "move_left",
    "move_right",
    "look_up",
    "look_down",
    "look_left",
    "look_right",
    "fire",
    "jump",
    "relay_reload",
    "relay_sprint",
];

component! {
    /// The active round and the current killcam viewpoint.
    #[derive(Default)]
    pub struct RelayStatus {
        pub camera: Option<Entity>,
        pub elapsed: u32,
        pub mode: u32,
        pub health: u32,
        pub ammo: u32,
        pub remaining: u32,
        pub boss_health: u32,
        pub view: u32,
        pub killer: u32,
        pub replay_frame: u32,
        pub replay_length: u32,
        pub elimination_frame: u32,
        pub playing: bool,
    }
}

impl RelayStatus {
    pub const READY: u32 = 0;
    pub const PLAY: u32 = 1;
    pub const PAUSED: u32 = 2;
    pub const DOWN: u32 = 3;
    pub const REVIEW: u32 = 4;
    pub const CLEAR: u32 = 5;
    pub const SYSTEMS: u32 = 6;
    pub const MAGAZINE: u32 = 18;
}

component! {
    /// A slot in the round's roster. The entity's Transform is its live physics pose.
    pub struct Combatant {
        pub slot: u32,
        pub health: u32,
        pub charge: u32,
        pub active: bool,
    }
    flags: OUTPUT
}

component! {
    /// Combat values latched at deployment. The director can tune them between rounds.
    pub struct RelayRules {
        pub pulse_damage: u32,
        pub shield_recovery: u32,
    }
}

impl Default for RelayRules {
    fn default() -> Self {
        Self {
            pulse_damage: 20,
            shield_recovery: 12,
        }
    }
}

pub struct RelayModule;

pub fn add(app: &mut App) -> Result<(), ModuleError> {
    app.add_module(crate::BodiesModule)?;
    app.add_module(RelayModule)?;
    let code = concat!(
        "const systemsOrigin = [47, 0, -2];\n",
        include_str!("../../scripts/advanced_scene.js"),
    );
    app.invoke("script.eval", json!({ "code": code }))
        .map_err(|error| ModuleError::Failed(format!("starting the systems deck: {error}")))?;
    Ok(())
}

impl Module for RelayModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("relay", env!("CARGO_PKG_VERSION"))
            .requires("luna.platform", "*")
            .requires("luna.renderer", "*")
            .requires("luna.physics", "*")
            .requires("luna.ui", "*")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let entity = ctx.singleton();
        let world = ctx.registry();
        world.register::<RelayStatus>();
        world.register::<Combatant>();
        world.insert(entity, (RelayRules::default(),));
        platform::set_title(world, luna::luna_i18n::msg("relay.title"));
        platform::set_actions(world, &json!({
            "actions": {
                "look_up": {"bindings": ["code:ArrowUp", "pad:right_y-"]},
                "look_down": {"bindings": ["code:ArrowDown", "pad:right_y+"]},
                "look_left": {"bindings": ["code:ArrowLeft", "pad:right_x-"]},
                "look_right": {"bindings": ["code:ArrowRight", "pad:right_x+"]},
                "fire": {"bindings": ["mouse:Left", "code:KeyF", "pad:trigger_right+"]},
                "relay_reload": {"bindings": ["code:KeyR", "pad:west"]},
                "relay_sprint": {"bindings": ["code:ShiftLeft", "code:ShiftRight", "pad:left_stick"]}
            }
        })).map_err(|e| ModuleError::Failed(e.to_string()))?;

        let actions =
            ACTIONS.map(|name| platform::action(world, name).expect("registered controls"));
        let cursor =
            world.channel_cursor(world.channel_id(InputEvent::NAME).expect("platform input"));
        let game = Match::default();
        let scene = Arc::new(Scene::load(world, &game.live).map_err(ModuleError::Failed)?);
        let hud = Hud::new(world).map_err(ModuleError::Failed)?;
        let hub = Arc::new(Mutex::new(State {
            game,
            input: Input::default(),
            cursor,
        }));

        let mut controls = hud.clone();
        let read = Arc::clone(&hub);
        let arena = Arc::clone(&scene);
        ctx.system(
            SystemDesc {
                exclusive: true,
                after: vec!["luna.platform.ingest".into()],
                ..SystemDesc::new("relay.input", Stage::First)
            },
            move |world, _: &mut luna::luna_ecs::QueryState<()>| {
                let mut state = read.lock().unwrap();
                state.read(world, &arena, actions, &mut controls);
            },
        )?;

        let step = Arc::clone(&hub);
        let arena = Arc::clone(&scene);
        ctx.system(
            SystemDesc {
                exclusive: true,
                before: vec![LABELS[0].into()],
                ..SystemDesc::new("relay.drive", Stage::Fixed)
            },
            move |world, _: &mut luna::luna_ecs::QueryState<()>| {
                let dt = world
                    .find_singleton(luna::luna_app::CORE)
                    .and_then(|e| world.get::<FixedTime>(e))
                    .map_or(1.0 / 60.0, |t| t.dt as f32);
                let State { game, input, .. } = &mut *step.lock().unwrap();
                game.prepare(world, &arena, input, dt);
            },
        )?;

        let step = Arc::clone(&hub);
        let arena = Arc::clone(&scene);
        ctx.system(
            SystemDesc {
                exclusive: true,
                after: vec![LABELS[2].into()],
                ..SystemDesc::new("relay.combat", Stage::Fixed)
            },
            move |world, _: &mut luna::luna_ecs::QueryState<()>| {
                let State { game, input, .. } = &mut *step.lock().unwrap();
                game.finish(world, &arena, input);
            },
        )?;

        ctx.add_system(Stage::Update, "relay.present", move |world| {
            let mut state = hub.lock().unwrap();
            if state.game.mode != RelayStatus::PLAY && state.input.capture_requested {
                state.capture(world, false);
            }
            let game = &state.game;
            let frame = game.visible();
            scene.draw(world, game);
            for (i, e) in scene.bodies.into_iter().enumerate() {
                let pilot = &game.live.pilots[i];
                let state = Combatant {
                    slot: i as u32,
                    health: pilot.health,
                    charge: pilot.charge,
                    active: pilot.health > 0 && (i != BOSS || game.live.boss_active),
                };
                if world.get::<Combatant>(e) != Some(&state) {
                    world.insert(e, (state,));
                }
            }
            hud.draw(world, game);
            world.insert(
                entity,
                (RelayStatus {
                    camera: Some(scene.camera),
                    elapsed: game.live.elapsed as u32,
                    mode: game.mode,
                    health: game.live.pilots[0].health,
                    ammo: frame.ammo,
                    remaining: frame.pilots[1..BOSS]
                        .iter()
                        .filter(|p| p.health > 0)
                        .count() as u32,
                    boss_health: frame.pilots[BOSS].health,
                    view: game.selected as u32,
                    killer: game.killer as u32,
                    replay_frame: game.index as u32,
                    replay_length: if game.mode == RelayStatus::REVIEW {
                        game.review.len() as u32
                    } else {
                        0
                    },
                    elimination_frame: game.death_at as u32,
                    playing: game.playing,
                },),
            );
        });
        Ok(())
    }
}

#[derive(Default)]
pub struct Input {
    pub movement: Vec2,
    pub sprint: bool,
    pub fire: bool,
    pub fire_edge: bool,
    pub reload: bool,
    pub jump: bool,
    capture_requested: bool,
    captured: bool,
}

struct State {
    game: Match,
    input: Input,
    cursor: EventCursor,
}

impl State {
    fn capture(&mut self, world: &Registry, request: bool) {
        self.input.capture_requested = request;
        self.input.captured = platform::main_window(world)
            .is_some_and(|w| luna::luna_platform::capture_pointer(&w, request));
        #[cfg(target_arch = "wasm32")]
        {
            self.input.captured = request
                && platform::main_window(world)
                    .is_some_and(|w| luna::luna_platform::pointer_is_locked(&w));
        }
    }

    fn command(&mut self, world: &mut Registry, scene: &Scene, command: Command) {
        match self.game.mode {
            RelayStatus::READY if command == Command::Systems => {
                self.game.mode = RelayStatus::SYSTEMS;
            }
            RelayStatus::READY if command == Command::Primary => {
                let rules = world
                    .find_singleton("relay")
                    .and_then(|e| world.get::<RelayRules>(e))
                    .copied()
                    .unwrap_or_default();
                self.game.rules = RelayRules {
                    pulse_damage: rules.pulse_damage.clamp(1, 100),
                    shield_recovery: rules.shield_recovery.min(Kind::Operator.max_health()),
                };
                self.game.start();
                self.capture(world, true);
            }
            RelayStatus::PLAY if command == Command::Pause => {
                self.game.mode = RelayStatus::PAUSED;
                self.capture(world, false);
            }
            RelayStatus::PAUSED => match command {
                Command::Primary | Command::Pause => {
                    self.game.start();
                    self.capture(world, true);
                }
                Command::Restart => self.game.reset(world, scene),
                _ => {}
            },
            RelayStatus::REVIEW => match command {
                Command::Primary | Command::Restart => self.game.reset(world, scene),
                Command::Toggle => self.game.toggle_review(),
                Command::View(i) if i < ROSTER => self.game.selected = i,
                Command::Cycle => self.game.selected = (self.game.selected + 1) % ROSTER,
                Command::Seek(s) => self.game.rewind(s),
                Command::Scrub(fraction) => {
                    self.game.playing = false;
                    self.game.index = (fraction.clamp(0.0, 1.0)
                        * (self.game.review.len() - 1) as f32)
                        .round() as usize;
                }
                _ => {}
            },
            RelayStatus::SYSTEMS
                if matches!(
                    command,
                    Command::Primary | Command::Pause | Command::Systems
                ) =>
            {
                self.game.reset(world, scene);
            }
            RelayStatus::CLEAR if command == Command::Primary => self.game.reset(world, scene),
            _ => {}
        }
    }

    fn read(
        &mut self,
        world: &mut Registry,
        scene: &Scene,
        actions: [Entity; ACTIONS.len()],
        hud: &mut Hud,
    ) {
        for command in hud.commands(world) {
            self.command(world, scene, command);
        }

        #[cfg(target_arch = "wasm32")]
        if self.input.capture_requested {
            let locked = platform::main_window(world)
                .is_some_and(|w| luna::luna_platform::pointer_is_locked(&w));
            if self.input.captured && !locked && self.game.mode == RelayStatus::PLAY {
                self.command(world, scene, Command::Pause);
            }
            self.input.captured = locked;
        }

        let mut relative = Vec2::ZERO;
        let mut keys = Vec::new();
        let mut focus_lost = false;
        let mut click = false;
        let mut source = 0;
        let menu_button_focused = hud.menu_button_focused(world);
        let events = world.read_events(&mut self.cursor).unwrap_or_else(|_| {
            world
                .read_events(&mut self.cursor)
                .expect("cursor at the retained input")
        });
        for record in events {
            let e = InputEvent::from_bytes(record.record);
            if e.kind == INPUT_WINDOW {
                source = e.id;
            }
            if source != 0 {
                continue;
            }
            match e.kind {
                INPUT_FOCUS_LOST => focus_lost = true,
                INPUT_POINTER_MOTION => relative += Vec2::new(e.dx, e.dy),
                INPUT_MOUSE_BUTTON if e.flags & INPUT_PRESSED != 0 => {
                    click |= world.symbol_name(luna::luna_ecs::Symbol(e.code)) == Some("Left");
                }
                INPUT_KEY if e.flags & (INPUT_PRESSED | INPUT_REPEAT) == INPUT_PRESSED => {
                    let key = world
                        .symbol_name(luna::luna_ecs::Symbol(e.code))
                        .or_else(|| world.symbol_name(luna::luna_ecs::Symbol(e.key)));
                    if let Some(command) =
                        key.and_then(|k| key_command(k, self.game.mode, menu_button_focused))
                    {
                        keys.push(command);
                    }
                }
                _ => {}
            }
        }

        if focus_lost && self.game.mode == RelayStatus::PLAY {
            self.command(world, scene, Command::Pause);
        }
        for command in keys {
            self.command(world, scene, command);
        }
        if click && self.game.mode == RelayStatus::PLAY && !self.input.captured {
            self.capture(world, true);
        }

        if self.game.mode != RelayStatus::PLAY {
            let Input {
                captured,
                capture_requested,
                ..
            } = self.input;
            self.input = Input {
                captured,
                capture_requested,
                ..Input::default()
            };
        } else {
            let states = actions.map(|e| world.get::<Action>(e).copied().unwrap_or_default());
            let [
                forward,
                back,
                left,
                right,
                up,
                down,
                turn_left,
                turn_right,
                fire,
                jump,
                reload,
                sprint,
            ] = states;
            let axis = |pos: Action, neg: Action| pos.strength - neg.strength;
            self.input.movement = Vec2::new(axis(right, left), axis(forward, back));
            let dt = world
                .find_singleton(luna::luna_app::CORE)
                .and_then(|e| world.get::<luna::luna_ecs::Time>(e))
                .map_or(1.0 / 60.0, |time| time.delta as f32)
                .min(0.05);
            let mut look = Vec2::new(axis(turn_right, turn_left), axis(down, up)) * (2.7 * dt);
            if self.input.captured && relative.is_finite() {
                // Radians per count of raw mouse motion: 1.8 degrees per millimetre of a
                // 800 DPI mouse, in the range shooters default to.
                look += relative.clamp_length_max(450.0) * 0.001;
            }
            self.game.turn(look);
            self.input.sprint = sprint.pressed != 0;
            self.input.jump |= jump.just_pressed != 0;
            self.input.fire = fire.pressed != 0;
            self.input.fire_edge |= fire.just_pressed != 0;
            self.input.reload |= reload.just_pressed != 0;
        }

        let paused = !self.game.live_step() && self.game.mode != RelayStatus::SYSTEMS;
        if let Some(entity) = world.find_singleton(PHYSICS)
            && world
                .get::<PhysicsSettings>(entity)
                .is_some_and(|s| s.paused != paused)
        {
            world.get_mut::<PhysicsSettings>(entity).unwrap().paused = paused;
        }
    }
}

fn key_command(key: &str, mode: u32, menu_button_focused: bool) -> Option<Command> {
    match key {
        "Enter" | "NumpadEnter" if mode == RelayStatus::REVIEW => Some(Command::Primary),
        "Enter" | "NumpadEnter" | "Space"
            if !menu_button_focused
                && matches!(
                    mode,
                    RelayStatus::READY
                        | RelayStatus::PAUSED
                        | RelayStatus::CLEAR
                        | RelayStatus::SYSTEMS
                ) =>
        {
            Some(Command::Primary)
        }
        "F1" if matches!(mode, RelayStatus::READY | RelayStatus::SYSTEMS) => Some(Command::Systems),
        "Escape"
            if matches!(
                mode,
                RelayStatus::PLAY | RelayStatus::PAUSED | RelayStatus::SYSTEMS
            ) =>
        {
            Some(Command::Pause)
        }
        "KeyR" if matches!(mode, RelayStatus::REVIEW | RelayStatus::PAUSED) => {
            Some(Command::Restart)
        }
        "Space" if mode == RelayStatus::REVIEW => Some(Command::Toggle),
        "Tab" if mode == RelayStatus::REVIEW => Some(Command::Cycle),
        "ArrowLeft" if mode == RelayStatus::REVIEW => Some(Command::Seek(-30)),
        "ArrowRight" if mode == RelayStatus::REVIEW => Some(Command::Seek(30)),
        _ => None,
    }
}
