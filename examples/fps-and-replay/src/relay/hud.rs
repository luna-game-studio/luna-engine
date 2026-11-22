use luna::luna_ecs::EventCursor;
use luna::luna_i18n::Text;
use luna::luna_scene::load_path;
use luna::luna_ui::{
    self as ui, MOUSE_IGNORE, UiCanvas, UiColorRect, UiMouse, UiOffsetTransform, UiPlace, events,
    style, text,
    widgets::{button::UiPressable, range},
};
use luna::{Entity, Registry};

use super::RelayStatus;
use super::match_play::{BOSS, BOSS_HEALTH, HZ, Kind, Match, OPPONENTS, RELOAD, ROSTER};

const TITLE: &str = "FPS and Replay";

const PANEL: [f32; 4] = [0.025, 0.047, 0.069, 0.96];
const INSET: [f32; 4] = [0.059, 0.103, 0.133, 0.96];
const RULE: [f32; 4] = [0.23, 0.37, 0.42, 0.90];
const WHITE: [f32; 4] = [0.94, 0.98, 1.0, 1.0];
const MUTED: [f32; 4] = [0.68, 0.81, 0.86, 1.0];
const MINT: [f32; 4] = [0.45, 0.98, 0.87, 1.0];
const AMBER: [f32; 4] = [1.0, 0.73, 0.40, 1.0];
const RED: [f32; 4] = [1.0, 0.37, 0.31, 1.0];
const SHIELD_SEGMENTS: usize = 12;
const AMMO_SEGMENTS: usize = RelayStatus::MAGAZINE as usize;
const REPLAY_TICKS: usize = 8;

#[derive(Clone, Copy, PartialEq)]
pub enum Command {
    Primary,
    Systems,
    Pause,
    Restart,
    Toggle,
    View(usize),
    Cycle,
    Seek(isize),
    Scrub(f32),
}

#[derive(Clone)]
pub struct Hud {
    root: Entity,
    live: Entity,
    radar: Entity,
    markers: [Entity; ROSTER],
    health: Entity,
    shield_segments: [Entity; SHIELD_SEGMENTS],
    ammo: Entity,
    ammo_segments: [Entity; AMMO_SEGMENTS],
    weapon_label: Entity,
    mission: Entity,
    objective_segments: [Entity; OPPONENTS],
    timer: Entity,
    crosshair: Entity,
    hit: Entity,
    damage: Entity,
    warning: Entity,
    eliminated: Entity,
    overlay: Entity,
    board: Entity,
    kicker: Entity,
    title: Entity,
    briefing: Entity,
    briefing_2: Entity,
    primary: Entity,
    restart: Entity,
    systems_button: Entity,
    systems: Entity,
    systems_return: Entity,
    video: Entity,
    review: Entity,
    review_title: Entity,
    review_seek: Entity,
    review_time: Entity,
    ticks: [Entity; REPLAY_TICKS],
    marker: Entity,
    toggle: Entity,
    redeploy: Entity,
    views: [Entity; ROSTER],
    cursor: EventCursor,
    pressed: u32,
    changed: u32,
}

struct Layout {
    font: Entity,
    display: Entity,
    controls: Controls,
}

struct Controls {
    idle: Entity,
    hover: Entity,
    selected: Entity,
    focus: Entity,
}

impl Hud {
    pub fn new(world: &mut Registry) -> Result<Self, String> {
        let font = load_path(world, "fonts/Inter_Regular.woff2")?;
        let display = load_path(world, "fonts/BarlowCondensed-Bold.ttf")?;
        let root = ui::screen_root(world).ok_or("FPS and Replay needs a screen root")?;
        let layout = Layout {
            font,
            display,
            controls: Controls::new(world),
        };

        let live = layout.area(world, root, [0., 0., 1., 1.], [0.; 4]);
        let top = panel(world, live, [0.5, 0., 0.5, 0.], [-150., 22., 150., 101.]);
        rule(world, top, [0., 0., 1., 0.], [0., 0., 0., 1.], RULE);
        rule(world, top, [0.5, 0., 0.5, 0.], [-30., 0., 30., 3.], MINT);
        layout.label(
            world,
            top,
            "RELAY 09",
            11.,
            MINT,
            [0., 0., 0.5, 0.],
            [16., 8., 0., 24.],
            left(),
        );
        let mission = layout.headline(
            world,
            top,
            "",
            26.,
            WHITE,
            [0., 0., 1., 0.],
            [16., 25., -12., 59.],
            left(),
        );
        let timer = layout.label(
            world,
            top,
            "00:00",
            12.,
            MUTED,
            [0.5, 0., 1., 0.],
            [0., 8., -16., 24.],
            right(),
        );
        let objective_segments = meter(world, top, [16., -15., -16., -10.]);

        let shield = panel(world, live, [0., 1., 0., 1.], [24., -128., 250., -24.]);
        rule(world, shield, [0., 0., 0., 1.], [0., 0., 3., 0.], MINT);
        rule(world, shield, [0., 0., 1., 0.], [3., 0., 0., 1.], RULE);
        layout.label(
            world,
            shield,
            "SHIELD",
            12.,
            MINT,
            [0.; 4],
            [16., 7., 135., 29.],
            left(),
        );
        let health = layout.headline(
            world,
            shield,
            "",
            48.,
            WHITE,
            [0.; 4],
            [15., 20., 114., 76.],
            left(),
        );
        layout.label(
            world,
            shield,
            &format!("/ {}", Kind::Operator.max_health()),
            15.,
            MUTED,
            [0.; 4],
            [103., 37., 194., 64.],
            left(),
        );
        let shield_segments = meter(world, shield, [16., -22., -16., -13.]);

        let magazine = panel(world, live, [1., 1., 1., 1.], [-250., -128., -24., -24.]);
        rule(world, magazine, [1., 0., 1., 1.], [-3., 0., 0., 0.], AMBER);
        rule(world, magazine, [0., 0., 1., 0.], [0., 0., -3., 1.], RULE);
        let weapon_label = layout.label(
            world,
            magazine,
            "PULSE EMITTER",
            12.,
            AMBER,
            [0., 0., 1., 0.],
            [15., 7., -15., 29.],
            right(),
        );
        let ammo = layout.headline(
            world,
            magazine,
            "",
            44.,
            WHITE,
            [0., 0., 1., 0.],
            [12., 20., -16., 77.],
            right(),
        );
        layout.label(
            world,
            magazine,
            "R · RELOAD",
            11.,
            MUTED,
            [0.; 4],
            [16., 40., 93., 61.],
            left(),
        );
        let ammo_segments = meter(world, magazine, [16., -22., -16., -13.]);

        let radar = panel(world, live, [1., 0., 1., 0.], [-197., 22., -24., 191.]);
        rule(world, radar, [0., 0., 1., 0.], [0., 0., 0., 1.], RULE);
        rule(world, radar, [1., 0., 1., 0.], [-25., 0., 0., 3.], MINT);
        layout.label(
            world,
            radar,
            "N",
            11.,
            MUTED,
            [0., 0., 1., 0.],
            [0., 2., 0., 22.],
            center(),
        );
        let map = layout.area(world, radar, [0., 0., 1., 1.], [15., 23., -15., -24.]);
        rule(world, map, [0., 0., 1., 1.], [0.; 4], INSET);
        for edge in [0.0, 0.25, 0.5, 0.75, 0.995] {
            rule(world, map, [edge, 0., edge, 1.], [0., 0., 1., 0.], RULE);
            rule(world, map, [0., edge, 1., edge], [0., 0., 0., 1.], RULE);
        }
        for [x0, y0, x1, y1] in [
            [0.448, 0.333, 0.552, 0.456],
            [0.103, 0.196, 0.286, 0.446],
            [0.714, 0.196, 0.897, 0.446],
            [0.063, 0.695, 0.201, 0.859],
            [0.799, 0.695, 0.937, 0.859],
            [0.284, 0.197, 0.716, 0.227],
            [0.41, 0.03, 0.59, 0.085],
        ] {
            rule(
                world,
                map,
                [x0, y0, x1, y1],
                [0.; 4],
                [0.36, 0.58, 0.65, 0.66],
            );
        }
        layout.label(
            world,
            radar,
            "STATION MAP",
            11.,
            MUTED,
            [0., 1., 1., 1.],
            [0., -22., 0., -3.],
            center(),
        );
        let markers = std::array::from_fn(|i| {
            let [r, g, b] = Kind::of(i).color();
            let size = if i == 0 || i == BOSS { 3. } else { 2. };
            rule(
                world,
                map,
                [0.5; 4],
                [-size, -size, size, size],
                [r, g, b, 1.],
            )
        });
        let warning = layout.label(
            world,
            live,
            "",
            17.,
            AMBER,
            [0., 0., 1., 0.],
            [0., 107., 0., 139.],
            center(),
        );
        let eliminated = layout.label(
            world,
            live,
            "",
            15.,
            WHITE,
            [0., 0.5, 1., 0.5],
            [0., 72., 0., 98.],
            center(),
        );

        let crosshair = layout.area(world, root, [0.5; 4], [-16., -16., 16., 16.]);
        world.insert(crosshair, (UiOffsetTransform::default(),));
        for (w, h, x, y) in [
            (7., 2., 0., 15.),
            (7., 2., 25., 15.),
            (2., 7., 15., 0.),
            (2., 7., 15., 25.),
            (2., 2., 15., 15.),
        ] {
            rule(
                world,
                crosshair,
                [0.; 4],
                [x - 1., y - 1., x + w + 1., y + h + 1.],
                [0., 0.05, 0.07, 0.82],
            );
            rule(world, crosshair, [0.; 4], [x, y, x + w, y + h], WHITE);
        }
        let hit = layout.label(
            world,
            root,
            "×",
            39.,
            MINT,
            [0.5; 4],
            [-24., -24., 24., 24.],
            center(),
        );
        let damage = layout.area(world, root, [0., 0., 1., 1.], [0.; 4]);
        for (a, b) in [
            ([0., 0., 0., 1.], [0., 0., 4., 0.]),
            ([1., 0., 1., 1.], [-4., 0., 0., 0.]),
            ([0., 0., 1., 0.], [0., 0., 0., 4.]),
            ([0., 1., 1., 1.], [0., -4., 0., 0.]),
        ] {
            rule(world, damage, a, b, RED);
        }

        let overlay = layout.area(world, root, [0., 0., 1., 1.], [0.; 4]);
        rule(
            world,
            overlay,
            [0., 0., 1., 1.],
            [0.; 4],
            [0.012, 0.027, 0.043, 0.17],
        );
        let board = panel(world, overlay, [0., 0.5, 0., 0.5], [36., -184., 548., 184.]);
        rule(world, board, [0., 0., 1., 0.], [0., 0., 0., 1.], RULE);
        rule(world, board, [0., 0., 0., 0.], [0., 0., 92., 3.], MINT);
        rule(world, board, [0., 0., 0., 1.], [0., 0., 1., 0.], RULE);
        rule(world, board, [0., 1., 1., 1.], [0., -1., 0., 0.], RULE);
        let kicker = layout.label(
            world,
            board,
            "RELAY 09  ·  COOLANT STATION",
            13.,
            MINT,
            [0.; 4],
            [28., 22., 392., 44.],
            left(),
        );
        let title = layout.headline(
            world,
            board,
            TITLE,
            77.,
            WHITE,
            [0., 0., 1., 0.],
            [25., 43., -23., 132.],
            left(),
        );
        rule(
            world,
            board,
            [0., 0., 1., 0.],
            [26., 143., -26., 208.],
            INSET,
        );
        rule(world, board, [0., 0., 0., 0.], [26., 143., 28., 208.], MINT);
        let briefing = layout.label(
            world,
            board,
            "",
            16.,
            WHITE,
            [0., 0., 1., 0.],
            [41., 151., -30., 175.],
            left(),
        );
        let briefing_2 = layout.label(
            world,
            board,
            "",
            14.,
            MUTED,
            [0., 0., 1., 0.],
            [41., 177., -30., 201.],
            left(),
        );
        let primary = layout.button(
            world,
            board,
            "Deploy",
            true,
            [0., 0., 0.56, 0.],
            [26., 229., -5., 281.],
        );
        let restart = layout.button(
            world,
            board,
            "Restart",
            false,
            [0.56, 0., 1., 0.],
            [5., 229., -26., 281.],
        );
        let systems_button = layout.button(
            world,
            board,
            "Systems [F1]",
            false,
            [0.56, 0., 1., 0.],
            [5., 229., -26., 281.],
        );
        rule(
            world,
            board,
            [0., 0., 1., 0.],
            [26., 298., -26., 299.],
            RULE,
        );
        layout.label(
            world,
            board,
            "WASD Move   ·   Shift Sprint   ·   Space Jump",
            12.,
            MUTED,
            [0., 0., 1., 0.],
            [26., 309., -19., 329.],
            left(),
        );
        layout.label(
            world,
            board,
            "Mouse Aim   ·   LMB / F Fire   ·   R Reload",
            12.,
            MUTED,
            [0., 0., 1., 0.],
            [26., 332., -19., 352.],
            left(),
        );

        let systems = layout.area(world, root, [0., 0., 1., 1.], [0.; 4]);
        let systems_header = panel(world, systems, [0., 0., 0., 0.], [24., 24., 382., 115.]);
        rule(
            world,
            systems_header,
            [0., 0., 1., 0.],
            [0., 0., 0., 2.],
            MINT,
        );
        layout.label(
            world,
            systems_header,
            "SYSTEMS DECK",
            25.,
            WHITE,
            [0., 0., 1., 0.],
            [17., 9., -17., 51.],
            left(),
        );
        layout.label(
            world,
            systems_header,
            "RIGID BODIES  ·  JOINTS  ·  SOFT BODIES",
            12.,
            MUTED,
            [0., 0., 1., 0.],
            [17., 56., -9., 77.],
            left(),
        );
        let deck_footer = panel(world, systems, [0., 1., 0., 1.], [24., -93., 416., -24.]);
        let systems_return = layout.button(
            world,
            deck_footer,
            "Back to briefing",
            true,
            [0.; 4],
            [12., 12., 186., 56.],
        );
        layout.label(
            world,
            deck_footer,
            "VEHICLE  ·  RAGDOLL  ·  STRANDS",
            12.,
            MUTED,
            [0.; 4],
            [201., 12., 385., 56.],
            left(),
        );
        let telemetry = panel(world, systems, [1., 0., 1., 0.], [-217., 24., -24., 164.]);
        layout.label(
            world,
            telemetry,
            "ARCHIVED SENSOR FEED",
            11.,
            MUTED,
            [0., 0., 1., 0.],
            [8., 3., -8., 24.],
            center(),
        );
        let video = node(
            world,
            telemetry,
            "video_player",
            [0., 0., 1., 1.],
            [8., 28., -8., -8.],
        );
        let clip = load_path(world, crate::CLIP)?;
        let player = world.get_mut::<luna::luna_video::UiVideo>(video).unwrap();
        player.stream = Some(clip);
        player.expand = true;
        player.looping = true;
        player.playing = true;
        player.paused = true;

        let review = layout.area(world, root, [0., 0., 1., 1.], [0.; 4]);
        let cap = panel(world, review, [0., 0., 0., 0.], [24., 22., 365., 114.]);
        rule(world, cap, [0., 0., 1., 0.], [0., 0., 0., 1.], RULE);
        rule(world, cap, [0., 0., 0., 1.], [0., 0., 3., 0.], AMBER);
        layout.label(
            world,
            cap,
            "KILLCAM",
            12.,
            AMBER,
            [0.; 4],
            [19., 11., 325., 32.],
            left(),
        );
        let review_title = layout.headline(
            world,
            cap,
            "",
            42.,
            WHITE,
            [0.; 4],
            [18., 28., 328., 83.],
            left(),
        );

        let strip = panel(world, review, [0., 1., 1., 1.], [24., -241., -24., -22.]);
        rule(world, strip, [0., 0., 1., 0.], [0., 0., 0., 1.], RULE);
        rule(world, strip, [0., 0., 0., 0.], [0., 0., 96., 3.], AMBER);
        let review_time = layout.label(
            world,
            strip,
            "",
            14.,
            WHITE,
            [0., 0., 0.5, 0.],
            [18., 8., -6., 32.],
            left(),
        );
        layout.label(
            world,
            strip,
            "Tab Next view   ·   Space Play/Pause   ·   ← → Seek",
            11.,
            MUTED,
            [0.5, 0., 1., 0.],
            [0., 8., -18., 32.],
            right(),
        );
        let slider_area = layout.area(world, strip, [0., 0., 1., 0.], [23., 34., -23., 66.]);
        let review_seek = node(world, slider_area, "hslider", [0., 0., 1., 1.], [0.; 4]);
        world.get_mut::<UiMouse>(review_seek).unwrap().cursor = 2;
        if let Some(slider) = world.get_mut::<range::UiRange>(review_seek) {
            slider.max = 1.0;
            slider.step = 0.0001;
        }
        let rail_style = |world: &mut Registry, color| {
            style::ThemeValue::StyleBox(Some(world.spawn((style::UiStyleBoxFlat {
                bg_color: color,
                corner_radii: [2; 4],
                content_margins: [0., 3., 0., 3.],
                ..style::UiStyleBoxFlat::default()
            },))))
        };
        let rail = rail_style(world, RULE);
        let fill = rail_style(world, MINT);
        style::set_overrides(
            world,
            review_seek,
            [
                ("slider", rail),
                ("grabber_area", fill),
                ("grabber_area_highlight", fill),
            ],
        )
        .expect("valid replay timeline styling");
        let ticks =
            std::array::from_fn(|_| rule(world, slider_area, [0.; 4], [-0.5, 1., 0.5, 10.], MUTED));
        let marker = rule(
            world,
            slider_area,
            [0.5, 0., 0.5, 1.],
            [-1., 0., 1., -1.],
            AMBER,
        );
        let views = std::array::from_fn(|i| {
            let column = i % 7;
            let x0 = column as f32 / 7.0;
            let x1 = (column + 1) as f32 / 7.0;
            let y = 68. + (i / 7) as f32 * 47.;
            let button = layout.button(
                world,
                strip,
                &Kind::callsign(i),
                false,
                [x0, 0., x1, 0.],
                [7., y, -7., y + 41.],
            );
            let [r, g, b] = Kind::of(i).color();
            rule(
                world,
                button,
                [0., 1., 1., 1.],
                [4., -3., -4., -2.],
                [r, g, b, 0.85],
            );
            let p = world.get_mut::<UiPressable>(button).unwrap();
            p.toggle_mode = true;
            button
        });
        let toggle = layout.button(
            world,
            strip,
            "Pause",
            false,
            [0., 1., 0., 1.],
            [12., -51., 160., -9.],
        );
        let redeploy = layout.button(
            world,
            strip,
            "Redeploy",
            true,
            [1., 1., 1., 1.],
            [-194., -51., -12., -9.],
        );
        Ok(Self {
            root,
            live,
            radar,
            markers,
            health,
            shield_segments,
            ammo,
            ammo_segments,
            weapon_label,
            mission,
            objective_segments,
            timer,
            crosshair,
            hit,
            damage,
            warning,
            eliminated,
            overlay,
            board,
            kicker,
            title,
            briefing,
            briefing_2,
            primary,
            restart,
            systems_button,
            systems,
            systems_return,
            video,
            review,
            review_title,
            review_seek,
            review_time,
            ticks,
            marker,
            toggle,
            redeploy,
            views,
            cursor: events::cursor(world),
            pressed: world.intern("pressed").0,
            changed: world.intern("value_changed").0,
        })
    }

    pub fn menu_button_focused(&self, world: &Registry) -> bool {
        ui::focus_owner(world, self.root)
            .is_some_and(|e| self.is_menu_button(e) && ui::shown_in(world, e) == Some(self.root))
    }

    fn is_menu_button(&self, e: Entity) -> bool {
        [
            self.primary,
            self.restart,
            self.systems_button,
            self.systems_return,
        ]
        .contains(&e)
    }

    pub fn commands(&mut self, world: &Registry) -> Vec<Command> {
        events::read(world, &mut self.cursor)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(event, _)| {
                let e = event.source?;
                if event.kind == self.changed && e == self.review_seek {
                    Some(Command::Scrub(event.f[0] as f32))
                } else if event.kind != self.pressed
                    || (event.cause == events::CAUSE_KEY && !self.is_menu_button(e))
                {
                    None
                } else if e == self.primary || e == self.redeploy || e == self.systems_return {
                    Some(Command::Primary)
                } else if e == self.systems_button {
                    Some(Command::Systems)
                } else if e == self.restart {
                    Some(Command::Restart)
                } else if e == self.toggle {
                    Some(Command::Toggle)
                } else {
                    self.views
                        .iter()
                        .position(|&view| view == e)
                        .map(Command::View)
                }
            })
            .collect()
    }

    pub fn draw(&self, world: &mut Registry, game: &Match) {
        let frame = game.visible();
        let mode = game.mode;
        let playing = mode == RelayStatus::PLAY;
        let replay = mode == RelayStatus::REVIEW;
        let down = mode == RelayStatus::DOWN;
        let systems = mode == RelayStatus::SYSTEMS;
        let player = frame.pilots[0];
        let pilot = frame.pilots[if replay { game.selected } else { 0 }];
        let render_live = playing || down;
        let width = world
            .get::<ui::UiRoot>(self.root)
            .map_or(1280., |r| r.size[0]);
        show(world, self.live, render_live);
        show(world, self.review, replay);
        show(world, self.overlay, !render_live && !replay && !systems);
        show(world, self.systems, systems);
        if let Some(player) = world.get_mut::<luna::luna_video::UiVideo>(self.video) {
            player.paused = !systems;
        }
        show(
            world,
            self.crosshair,
            (playing || replay) && pilot.health > 0,
        );
        world
            .get_mut::<UiOffsetTransform>(self.crosshair)
            .unwrap()
            .scale = [1.0 + pilot.recoil as f32 * 0.040; 2];
        show(world, self.hit, (playing || replay) && pilot.hit > 0);
        show(
            world,
            self.damage,
            (playing || down || replay) && pilot.damage > 0,
        );

        if render_live {
            let left = frame.pilots[1..BOSS]
                .iter()
                .filter(|p| p.health > 0)
                .count();
            set(
                world,
                self.mission,
                if frame.boss_active {
                    format!("WARDEN    {} / {BOSS_HEALTH}", frame.pilots[BOSS].health)
                } else {
                    format!("DRONES    {left:02} / {OPPONENTS}")
                },
            );
            let (remaining, accent) = if frame.boss_active {
                (frame.pilots[BOSS].health as f32 / BOSS_HEALTH as f32, AMBER)
            } else {
                (left as f32 / OPPONENTS as f32, MINT)
            };
            fill_meter(world, self.objective_segments, remaining, accent);
            let secs = frame.elapsed / HZ;
            set(
                world,
                self.timer,
                format!("{:02}:{:02}", secs / 60, secs % 60),
            );
            set(world, self.health, format!("{:03}", player.health));
            let shield = player.health as f32 / Kind::Operator.max_health() as f32;
            fill_meter(
                world,
                self.shield_segments,
                shield,
                if shield > 0.3 { MINT } else { RED },
            );
            set(
                world,
                self.ammo,
                format!("{:02} / {:02}", frame.ammo, RelayStatus::MAGAZINE),
            );
            set(
                world,
                self.weapon_label,
                if frame.reload > 0 {
                    "RECHARGING"
                } else {
                    "PULSE EMITTER"
                },
            );
            let magazine = if frame.reload > 0 {
                1. - frame.reload as f32 / RELOAD as f32
            } else {
                frame.ammo as f32 / RelayStatus::MAGAZINE as f32
            };
            fill_meter(world, self.ammo_segments, magazine, AMBER);
            set(
                world,
                self.warning,
                if down {
                    "OPERATOR DOWN"
                } else if frame.pilots[BOSS].charge > 0 {
                    "PULSE CHARGING  ·  MOVE BEYOND THE RING OR TAKE COVER"
                } else if frame.pilots[9..BOSS].iter().any(|p| p.charge > 0) {
                    "LANCER LOCK  ·  BREAK LINE OF SIGHT"
                } else if frame.boss_active && frame.pilots[BOSS].health <= BOSS_HEALTH / 2 {
                    "WARDEN OVERDRIVE"
                } else if frame.boss_active {
                    "WARDEN ONLINE"
                } else {
                    ""
                },
            );
            let notice = frame
                .last_eliminated
                .filter(|_| frame.elapsed.saturating_sub(frame.last_eliminated_time) < 102);
            set(
                world,
                self.eliminated,
                notice
                    .map(|i| format!("DISABLED   {}", Kind::callsign(i)))
                    .unwrap_or_default(),
            );
            show(world, self.radar, !down && width >= 730.);
            for (i, marker) in self.markers.iter().copied().enumerate() {
                let p = frame.pilots[i];
                let x = (p.position.x / 72.0 + 0.5).clamp(0.017, 0.983);
                let y = (p.position.z / 56.0 + 0.5).clamp(0.021, 0.979);
                world.get_mut::<UiPlace>(marker).unwrap().anchors = [x, y, x, y];
                show(
                    world,
                    marker,
                    p.health > 0 && (i != BOSS || frame.boss_active),
                );
            }
        } else if replay {
            let since = (game.index as isize - game.death_at as isize) as f32 / HZ as f32;
            set(
                world,
                self.review_time,
                format!(
                    "{since:+.1}s   /   FINAL HIT BY {}",
                    Kind::callsign(game.killer)
                ),
            );
            let status = if pilot.health == 0 {
                "  /  OFFLINE"
            } else {
                ""
            };
            set(
                world,
                self.review_title,
                format!("{}{status}", Kind::callsign(game.selected)),
            );
            set(
                world,
                self.toggle,
                if game.playing {
                    "Pause"
                } else if game.index + 1 == game.review.len() {
                    "Replay"
                } else {
                    "Play"
                },
            );
            let last = game.review.len().saturating_sub(1).max(1) as f64;
            let _ = range::set_value_silent(world, self.review_seek, game.index as f64 / last);
            let death = game.death_at as f32 / last as f32;
            world.get_mut::<UiPlace>(self.marker).unwrap().anchors = [death, 0., death, 1.];
            for (i, tick) in self.ticks.iter().copied().enumerate() {
                let second = i as isize - (REPLAY_TICKS as isize - 2);
                let frame = game.death_at as isize + second * HZ as isize;
                let x = frame as f32 / last as f32;
                show(world, tick, second != 0 && (0.0..=1.0).contains(&x));
                world.get_mut::<UiPlace>(tick).unwrap().anchors = [x, 0., x, 0.];
            }
            for (i, view) in self.views.iter().copied().enumerate() {
                if let Some(press) = world.get_mut::<UiPressable>(view) {
                    press.pressed = game.selected == i;
                }
            }
            keep_labels_in_bounds(world, self.views, width);
        } else {
            let (kicker, title, line1, line2, action) = match mode {
                RelayStatus::PAUSED => (
                    "RELAY 09  ·  COOLANT STATION",
                    "PAUSED",
                    "Your operation is on hold.",
                    "Press Esc or Enter to resume.",
                    "Resume",
                ),
                RelayStatus::CLEAR => (
                    "MISSION COMPLETE",
                    "RELAY SECURE",
                    "All drones and the Warden are disabled.",
                    "The coolant network is back online.",
                    "New round",
                ),
                _ => (
                    "RELAY 09  ·  COOLANT STATION",
                    TITLE,
                    "Clear the three drone squads.",
                    "Disable the Warden beyond the reactor.",
                    "Deploy [Enter]",
                ),
            };
            set(world, self.kicker, kicker);
            set(world, self.title, title);
            set(world, self.briefing, line1);
            set(world, self.briefing_2, line2);
            set(world, self.primary, action);
            show(world, self.restart, mode == RelayStatus::PAUSED);
            show(world, self.systems_button, mode == RelayStatus::READY);
            let gutter = if width >= 760. { 36. } else { 20. };
            let board_width = (width - gutter * 2.).clamp(275., 512.);
            let place = world.get_mut::<UiPlace>(self.board).unwrap();
            place.offsets[0] = gutter;
            place.offsets[2] = gutter + board_width;
            if let Some(settings) = world
                .get::<text::UiLabel>(self.title)
                .and_then(|label| label.settings)
            {
                world
                    .get_mut::<text::UiLabelSettings>(settings)
                    .unwrap()
                    .font_size = (board_width * 0.153).clamp(42., 77.);
            }
        }
    }
}

fn meter<const N: usize>(world: &mut Registry, parent: Entity, offsets: [f32; 4]) -> [Entity; N] {
    let track = node(world, parent, "control", [0., 1., 1., 1.], offsets);
    std::array::from_fn(|i| {
        let left = i as f32 / N as f32;
        let right = (i + 1) as f32 / N as f32;
        let cell = rule(
            world,
            track,
            [left, 0., right, 1.],
            [0., 0., -2., 0.],
            INSET,
        );
        rule(world, cell, [0., 0., 1., 1.], [0.; 4], MINT)
    })
}

fn fill_meter<const N: usize>(
    world: &mut Registry,
    meter: [Entity; N],
    amount: f32,
    color: [f32; 4],
) {
    for (i, segment) in meter.into_iter().enumerate() {
        let fill = (amount * N as f32 - i as f32).clamp(0., 1.);
        world.get_mut::<UiPlace>(segment).unwrap().anchors[2] = fill;
        world.get_mut::<UiColorRect>(segment).unwrap().color = color;
    }
}

fn keep_labels_in_bounds(world: &mut Registry, views: [Entity; ROSTER], width: f32) {
    for (i, view) in views.into_iter().enumerate() {
        let compact = width < 800.;
        let text = if compact {
            let prefix = match Kind::of(i) {
                Kind::Operator => "OP",
                Kind::Sentinel => "SE",
                Kind::Skimmer => "SK",
                Kind::Lancer => "LA",
                Kind::Warden => "WA",
            };
            if i == 0 || i == BOSS {
                prefix.into()
            } else {
                format!("{prefix} {}", (i - 1) % 4 + 1)
            }
        } else {
            Kind::callsign(i)
        };
        set(world, view, text);
    }
}

fn show(world: &mut Registry, e: Entity, visible: bool) {
    if world
        .get::<UiCanvas>(e)
        .is_some_and(|c| c.visible != visible)
    {
        world.get_mut::<UiCanvas>(e).unwrap().visible = visible;
    }
}

fn set(world: &mut Registry, entity: Entity, value: impl Into<Text>) {
    text::set_text(world, entity, value);
}

fn left() -> u8 {
    text::ALIGN_LEFT
}
fn right() -> u8 {
    text::ALIGN_RIGHT
}
fn center() -> u8 {
    text::ALIGN_H_CENTER
}

fn node(
    world: &mut Registry,
    parent: Entity,
    kind: &str,
    anchors: [f32; 4],
    offsets: [f32; 4],
) -> Entity {
    let e = ui::spawn(world, kind, Some(parent)).expect("a built-in UI kind");
    let place = world.get_mut::<UiPlace>(e).unwrap();
    place.anchors = anchors;
    place.offsets = offsets;
    if !matches!(kind, "button" | "hslider") {
        world.get_mut::<UiMouse>(e).unwrap().filter = MOUSE_IGNORE;
    }
    e
}

fn rule(
    world: &mut Registry,
    parent: Entity,
    anchors: [f32; 4],
    offsets: [f32; 4],
    color: [f32; 4],
) -> Entity {
    let e = node(world, parent, "color_rect", anchors, offsets);
    world.insert(e, (UiColorRect { color },));
    e
}

fn panel(world: &mut Registry, parent: Entity, anchors: [f32; 4], offsets: [f32; 4]) -> Entity {
    rule(world, parent, anchors, offsets, PANEL)
}

impl Layout {
    fn area(
        &self,
        world: &mut Registry,
        parent: Entity,
        anchors: [f32; 4],
        offsets: [f32; 4],
    ) -> Entity {
        node(world, parent, "control", anchors, offsets)
    }

    #[allow(clippy::too_many_arguments)]
    fn label(
        &self,
        world: &mut Registry,
        parent: Entity,
        caption: &str,
        size: f32,
        color: [f32; 4],
        anchors: [f32; 4],
        offsets: [f32; 4],
        align: u8,
    ) -> Entity {
        let e = node(world, parent, "label", anchors, offsets);
        let style = world.spawn((text::UiLabelSettings {
            font: Some(self.font),
            font_color: color,
            font_size: size,
            shadow_offset: [0., 1.],
            ..text::UiLabelSettings::default()
        },));
        world.insert(
            e,
            (text::UiLabel {
                settings: Some(style),
                h_align: align,
                v_align: text::VALIGN_CENTER,
                ..text::UiLabel::default()
            },),
        );
        set(world, e, caption);
        e
    }

    #[allow(clippy::too_many_arguments)]
    fn headline(
        &self,
        world: &mut Registry,
        parent: Entity,
        caption: &str,
        size: f32,
        color: [f32; 4],
        anchors: [f32; 4],
        offsets: [f32; 4],
        align: u8,
    ) -> Entity {
        let entity = self.label(world, parent, caption, size, color, anchors, offsets, align);
        let settings = world
            .get::<text::UiLabel>(entity)
            .unwrap()
            .settings
            .unwrap();
        world
            .get_mut::<text::UiLabelSettings>(settings)
            .unwrap()
            .font = Some(self.display);
        entity
    }

    fn button(
        &self,
        world: &mut Registry,
        parent: Entity,
        caption: &str,
        primary: bool,
        anchors: [f32; 4],
        offsets: [f32; 4],
    ) -> Entity {
        use style::ThemeValue::{Color, Font, FontSize, StyleBox};
        let e = node(world, parent, "button", anchors, offsets);
        world.get_mut::<UiMouse>(e).unwrap().cursor = 2;
        let c = &self.controls;
        let base = if primary { c.selected } else { c.idle };
        let color = if primary { PANEL } else { WHITE };
        style::set_overrides(
            world,
            e,
            [
                ("normal", StyleBox(Some(base))),
                ("hover", StyleBox(Some(c.hover))),
                ("pressed", StyleBox(Some(c.selected))),
                ("hover_pressed", StyleBox(Some(c.selected))),
                ("focus", StyleBox(Some(c.focus))),
                ("font", Font(Some(self.font))),
                ("font_size", FontSize(14)),
                ("font_color", Color(color)),
                ("font_focus_color", Color(color)),
                ("font_hover_color", Color(WHITE)),
                ("font_pressed_color", Color(PANEL)),
                ("font_hover_pressed_color", Color(PANEL)),
            ],
        )
        .expect("valid button styling");
        set(world, e, caption);
        e
    }
}

impl Controls {
    fn new(world: &mut Registry) -> Self {
        let mut paint = |background, border, filled| {
            world.spawn((style::UiStyleBoxFlat {
                bg_color: background,
                border_color: border,
                border_widths: [1; 4],
                corner_radii: [4; 4],
                content_margins: [4.0; 4],
                draw_center: filled,
                ..style::UiStyleBoxFlat::default()
            },))
        };
        Self {
            idle: paint(INSET, RULE, true),
            hover: paint([0.14, 0.26, 0.30, 1.0], MINT, true),
            selected: paint(MINT, MINT, true),
            focus: paint([0.; 4], WHITE, false),
        }
    }
}
