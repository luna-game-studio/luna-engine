use std::f32::consts::{FRAC_PI_4, PI, TAU};

use luna::luna_ecs::EventCursor;
use luna::luna_i18n::Text;
use luna::luna_scene::load_path;
use luna::luna_ui::{
    self as ui, MOUSE_IGNORE, UiCanvas, UiColorRect, UiModulate, UiMouse, UiPlace, UiTransform,
    events, style, text,
    widgets::{button::UiPressable, range},
};
use luna::{Entity, Registry};

use super::RelayStatus;
use super::match_play::{BOSS, BOSS_HEALTH, HZ, Kind, Match, OPPONENTS, RELOAD, ROSTER};

const TITLE: &str = "FPS and Replay";

const GLASS: [f32; 4] = [0.010, 0.024, 0.035, 0.80];
const LETTERBOX: [f32; 4] = [0.0, 0.006, 0.010, 0.93];
const SHADE: [f32; 3] = [0.004, 0.012, 0.020];
const EDGE: [f32; 4] = [0.50, 0.90, 0.84, 0.30];
const RULE: [f32; 4] = [0.62, 0.82, 0.86, 0.24];
const TRACK: [f32; 4] = [0.60, 0.80, 0.85, 0.15];
const WHITE: [f32; 4] = [0.95, 0.98, 1.0, 1.0];
const SOFT: [f32; 4] = [0.84, 0.90, 0.92, 1.0];
const MUTED: [f32; 4] = [0.60, 0.71, 0.75, 1.0];
const INK: [f32; 4] = [0.015, 0.040, 0.050, 1.0];
const MINT: [f32; 4] = [0.45, 0.98, 0.87, 1.0];
const AMBER: [f32; 4] = [1.0, 0.73, 0.40, 1.0];
const RED: [f32; 4] = [1.0, 0.34, 0.29, 1.0];

const SHIELD_SEGMENTS: usize = 12;
const AMMO_SEGMENTS: usize = RelayStatus::MAGAZINE as usize;
const REPLAY_TICKS: usize = 8;
const COMPASS_MARKS: usize = 24;
const COMPASS_HALF: f32 = 190.;
const COMPASS_SCALE: f32 = 118.;
/// Frames a hit marker and a damage flash last, as the match counts them down.
const HIT_FRAMES: u32 = 12;
const DAMAGE_FRAMES: u32 = 22;
/// Frames the elimination notice stays up.
const NOTICE_FRAMES: usize = 102;
/// Shield fraction below which the shield reads as critical.
const CRITICAL: f32 = 0.3;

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
    compass: Entity,
    compass_marks: [Entity; COMPASS_MARKS],
    bearing: Entity,
    health: Entity,
    shield_label: Entity,
    shield_accent: Entity,
    shield_segments: [Entity; SHIELD_SEGMENTS],
    ammo: Entity,
    ammo_segments: [Entity; AMMO_SEGMENTS],
    weapon_label: Entity,
    mission: Entity,
    objective_segments: [Entity; OPPONENTS],
    timer: Entity,
    crosshair: Entity,
    arms: [Entity; 4],
    hit: Entity,
    hit_strokes: [(Entity, Entity); 4],
    reload: Entity,
    reload_label: Entity,
    reload_fill: Entity,
    damage: Entity,
    warning: Entity,
    warning_text: Entity,
    warning_style: Entity,
    eliminated: Entity,
    eliminated_text: Entity,
    eliminated_tag: Entity,
    overlay: Entity,
    board: Entity,
    kicker: Entity,
    title: Entity,
    tagline: Entity,
    section: Entity,
    briefing: Entity,
    briefing_2: Entity,
    roster_intel: Entity,
    keys: Entity,
    chips: [Entity; 3],
    primary: Entity,
    restart: Entity,
    systems_button: Entity,
    systems: Entity,
    systems_return: Entity,
    video: Entity,
    review: Entity,
    review_state: Entity,
    review_rec: Entity,
    review_killer: Entity,
    review_title: Entity,
    review_class: Entity,
    review_status: Entity,
    review_stripe: Entity,
    review_view: Entity,
    review_seek: Entity,
    review_time: Entity,
    ticks: [Entity; REPLAY_TICKS],
    marker: Entity,
    toggle: Entity,
    redeploy: Entity,
    views: [Entity; ROSTER],
    killer_tags: [Entity; ROSTER],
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
    primary: Entity,
    primary_hover: Entity,
    focus: Entity,
    classes: [Entity; 5],
}

/// How a plate is painted: fill, a border, chamfered corners (top left, top right, bottom
/// right, bottom left) and a soft drop shadow.
#[derive(Clone, Copy)]
struct Look {
    fill: [f32; 4],
    edge: [f32; 4],
    border: i32,
    cut: [i32; 4],
    shadow: i32,
}

impl Look {
    const fn glass(cut: [i32; 4]) -> Self {
        Self {
            fill: GLASS,
            edge: EDGE,
            border: 1,
            cut,
            shadow: 10,
        }
    }

    const fn solid(fill: [f32; 4]) -> Self {
        Self {
            fill,
            edge: fill,
            border: 0,
            cut: [0; 4],
            shadow: 0,
        }
    }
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

        let damage = layout.area(world, root, [0., 0., 1., 1.], [0.; 4]);
        for edge in 0..4 {
            fade(world, damage, edge, 132., [0.85, 0.06, 0.04], 0.42, 22);
        }
        world.insert(damage, (UiModulate::default(),));

        let live = layout.area(world, root, [0., 0., 1., 1.], [0.; 4]);
        fade(world, live, 1, 96., SHADE, 0.45, 12);

        // Compass tape and objective, top centre. The plate, tape and bearing show together.
        let compass = layout.area(world, live, [0., 0., 1., 1.], [0.; 4]);
        plate(
            world,
            compass,
            [0.5, 0., 0.5, 0.],
            [-COMPASS_HALF - 12., 6., COMPASS_HALF + 12., 40.],
            Look {
                fill: [GLASS[0], GLASS[1], GLASS[2], 0.38],
                cut: [0, 0, 10, 10],
                ..Look::solid(GLASS)
            },
        );
        let tape = layout.area(
            world,
            compass,
            [0.5, 0., 0.5, 0.],
            [-COMPASS_HALF, 10., COMPASS_HALF, 38.],
        );
        world.get_mut::<UiCanvas>(tape).unwrap().clip_contents = true;
        rule(world, tape, [0., 1., 1., 1.], [0., -1., 0., 0.], RULE);
        const NAMES: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
        let compass_marks = std::array::from_fn(|i| {
            let mark = layout.area(world, tape, [0.5, 0., 0.5, 1.], [-16., 0., 16., 0.]);
            world.insert(mark, (UiModulate::default(),));
            if i % 3 == 0 {
                let cardinal = i % 6 == 0;
                layout.headline(
                    world,
                    mark,
                    NAMES[i / 3],
                    if cardinal { 17. } else { 13. },
                    if i == 0 {
                        MINT
                    } else if cardinal {
                        WHITE
                    } else {
                        MUTED
                    },
                    [0., 0., 1., 0.],
                    [0., -1., 0., 19.],
                    center(),
                );
                rule(world, mark, [0.5, 1., 0.5, 1.], [-1., -7., 1., -1.], SOFT);
            } else {
                rule(
                    world,
                    mark,
                    [0.5, 1., 0.5, 1.],
                    [-0.5, -5., 0.5, -1.],
                    MUTED,
                );
            }
            mark
        });
        diamond(world, compass, [0.5, 0., 0.5, 0.], [0., 41.], 3.5, MINT);
        let bearing = layout.headline(
            world,
            compass,
            "000",
            13.,
            MINT,
            [0.5, 0., 0.5, 0.],
            [-30., 45., 30., 61.],
            center(),
        );

        let (top, _) = plate(
            world,
            live,
            [0.5, 0., 0.5, 0.],
            [-150., 66., 150., 126.],
            Look::glass([0, 0, 10, 10]),
        );
        layout.label(
            world,
            top,
            "RELAY 09",
            10.,
            MINT,
            [0.; 4],
            [14., 7., 120., 21.],
            left(),
        );
        let timer = layout.label(
            world,
            top,
            "00:00",
            11.,
            MUTED,
            [1., 0., 1., 0.],
            [-120., 7., -14., 21.],
            right(),
        );
        let mission = layout.headline(
            world,
            top,
            "",
            25.,
            WHITE,
            [0., 0., 1., 0.],
            [14., 17., -14., 45.],
            center(),
        );
        let objective_segments = pips(world, top, [0., 1., 1., 1.], [14., -12., -14., -7.], 3);

        let (warning, warning_style) = plate(
            world,
            live,
            [0.5, 0., 0.5, 0.],
            [-180., 138., 180., 166.],
            Look {
                fill: [0.35, 0.18, 0.02, 0.55],
                edge: AMBER,
                border: 1,
                cut: [10, 0, 10, 0],
                shadow: 0,
            },
        );
        let warning_text = layout.headline(
            world,
            warning,
            "",
            17.,
            WHITE,
            [0., 0., 1., 1.],
            [0.; 4],
            center(),
        );

        // Shield, bottom left.
        let (shield, _) = plate(
            world,
            live,
            [0., 1., 0., 1.],
            [24., -114., 300., -24.],
            Look::glass([0, 14, 0, 0]),
        );
        let shield_accent = rule(world, shield, [0., 0., 0., 1.], [0., 0., 3., 0.], MINT);
        let shield_label = layout.label(
            world,
            shield,
            "SHIELD",
            10.,
            MINT,
            [0.; 4],
            [17., 8., 200., 22.],
            left(),
        );
        let health = layout.headline(
            world,
            shield,
            "",
            50.,
            WHITE,
            [0.; 4],
            [15., 16., 98., 70.],
            left(),
        );
        layout.headline(
            world,
            shield,
            &format!("/ {}", Kind::Operator.max_health()),
            20.,
            MUTED,
            [0.; 4],
            [86., 37., 170., 63.],
            left(),
        );
        let shield_segments = pips(world, shield, [0., 1., 1., 1.], [17., -18., -17., -10.], 1);

        // Emitter, bottom right.
        let (magazine, _) = plate(
            world,
            live,
            [1., 1., 1., 1.],
            [-300., -114., -24., -24.],
            Look::glass([14, 0, 0, 0]),
        );
        rule(world, magazine, [1., 0., 1., 1.], [-3., 0., 0., 0.], AMBER);
        let weapon_label = layout.label(
            world,
            magazine,
            "PULSE EMITTER",
            10.,
            AMBER,
            [0., 0., 1., 0.],
            [17., 8., -17., 22.],
            right(),
        );
        let ammo = layout.headline(
            world,
            magazine,
            "",
            50.,
            WHITE,
            [1., 0., 1., 0.],
            [-150., 16., -66., 70.],
            right(),
        );
        layout.headline(
            world,
            magazine,
            &format!("/ {}", RelayStatus::MAGAZINE),
            20.,
            MUTED,
            [1., 0., 1., 0.],
            [-62., 37., -17., 63.],
            left(),
        );
        layout.chip(world, magazine, "R", false, [0.; 4], [17., 38., 37., 58.]);
        layout.label(
            world,
            magazine,
            "RELOAD",
            10.,
            MUTED,
            [0.; 4],
            [43., 38., 120., 58.],
            left(),
        );
        let ammo_segments = pips(
            world,
            magazine,
            [0., 1., 1., 1.],
            [17., -18., -17., -10.],
            1,
        );

        // Station map, top right.
        let (radar, _) = plate(
            world,
            live,
            [1., 0., 1., 0.],
            [-222., 16., -24., 196.],
            Look::glass([0, 0, 12, 0]),
        );
        layout.label(
            world,
            radar,
            "STATION MAP",
            10.,
            MUTED,
            [0.; 4],
            [12., 6., 150., 20.],
            left(),
        );
        layout.headline(
            world,
            radar,
            "N",
            13.,
            MINT,
            [1., 0., 1., 0.],
            [-30., 4., -12., 22.],
            center(),
        );
        let map = layout.area(world, radar, [0., 0., 1., 1.], [12., 25., -12., -12.]);
        rule(
            world,
            map,
            [0., 0., 1., 1.],
            [0.; 4],
            [0.02, 0.05, 0.065, 0.85],
        );
        for edge in [0.25, 0.5, 0.75] {
            rule(world, map, [edge, 0., edge, 1.], [0., 0., 1., 0.], TRACK);
            rule(world, map, [0., edge, 1., edge], [0., 0., 0., 1.], TRACK);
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
            // West rooms are the coolant side, east rooms the cargo side.
            let tint = if x1 < 0.5 {
                MINT
            } else if x0 > 0.5 {
                AMBER
            } else {
                SOFT
            };
            plate(
                world,
                map,
                [x0, y0, x1, y1],
                [0.; 4],
                Look {
                    fill: [tint[0], tint[1], tint[2], 0.14],
                    edge: [tint[0], tint[1], tint[2], 0.55],
                    border: 1,
                    ..Look::solid(GLASS)
                },
            );
        }
        brackets(world, map, 9., 1., MUTED);
        let markers = std::array::from_fn(|i| {
            let [r, g, b] = Kind::of(i).color();
            if i == 0 {
                let you = layout.area(world, map, [0.5; 4], [0.; 4]);
                world.insert(
                    you,
                    (UiTransform {
                        pivot_ratio: [0.; 2],
                        ..UiTransform::default()
                    },),
                );
                rule(world, you, [0.; 4], [-1., -15., 1., -5.], [r, g, b, 0.9]);
                diamond(world, you, [0.; 4], [0., 0.], 4.5, [r, g, b, 1.]);
                you
            } else {
                let size = if i == BOSS { 6. } else { 3.5 };
                diamond(world, map, [0.5; 4], [0., 0.], size, [r, g, b, 1.])
            }
        });

        let (eliminated, _) = plate(
            world,
            live,
            [0.5; 4],
            [-120., 74., 120., 104.],
            Look {
                shadow: 0,
                ..Look::glass([0, 0, 10, 0])
            },
        );
        let eliminated_tag = rule(world, eliminated, [0., 0., 0., 1.], [0., 0., 4., 0.], RED);
        layout.label(
            world,
            eliminated,
            "DISABLED",
            10.,
            MUTED,
            [0., 0., 0., 1.],
            [16., 0., 100., 0.],
            left(),
        );
        let eliminated_text = layout.headline(
            world,
            eliminated,
            "",
            19.,
            WHITE,
            [0., 0., 1., 1.],
            [80., 0., -16., 0.],
            right(),
        );

        let (reload, _) = plate(
            world,
            live,
            [0.5; 4],
            [-58., 30., 58., 58.],
            Look {
                shadow: 0,
                edge: [0.; 4],
                ..Look::glass([0; 4])
            },
        );
        let reload_label = layout.label(
            world,
            reload,
            "",
            10.,
            AMBER,
            [0., 0., 1., 0.],
            [0., 3., 0., 17.],
            center(),
        );
        let reload_track = rule(
            world,
            reload,
            [0., 1., 1., 1.],
            [10., -8., -10., -5.],
            TRACK,
        );
        let reload_fill = rule(world, reload_track, [0., 0., 0., 1.], [0.; 4], AMBER);

        // Crosshair: four arms that spread with recoil around a centre dot.
        let crosshair = layout.area(world, root, [0.5; 4], [0.; 4]);
        let arm = |world: &mut Registry, offsets: [f32; 4]| {
            let outline = rule(world, crosshair, [0.; 4], offsets, [0., 0.03, 0.05, 0.7]);
            rule(world, outline, [0., 0., 1., 1.], [1., 1., -1., -1.], WHITE);
            outline
        };
        let arms = std::array::from_fn(|_| arm(world, [0.; 4]));
        arm(world, [-2., -2., 2., 2.]);

        let hit = layout.area(world, root, [0.5; 4], [0.; 4]);
        world.insert(hit, (UiModulate::default(),));
        let hit_strokes = [[1., 1.], [-1., 1.], [-1., -1.], [1., -1.]].map(|[sx, sy]| {
            let stroke = layout.area(world, hit, [0.; 4], [0.; 4]);
            world.insert(
                stroke,
                (UiTransform {
                    rotation: sx * sy * FRAC_PI_4,
                    pivot_ratio: [0.; 2],
                    ..UiTransform::default()
                },),
            );
            let outline = rule(
                world,
                stroke,
                [0.; 4],
                [-5., -2., 5., 2.],
                [0., 0.03, 0.05, 0.6],
            );
            let ink = rule(world, outline, [0., 0., 1., 1.], [1., 1., -1., -1.], WHITE);
            (stroke, ink)
        });

        // Title screen, pause and debrief.
        let overlay = layout.area(world, root, [0., 0., 1., 1.], [0.; 4]);
        rule(
            world,
            overlay,
            [0., 0., 1., 1.],
            [0.; 4],
            [SHADE[0], SHADE[1], SHADE[2], 0.16],
        );
        fade(world, overlay, 0, 820., SHADE, 0.90, 48);
        fade(world, overlay, 3, 150., SHADE, 0.70, 16);
        layout.label(
            world,
            overlay,
            "LUNA ENGINE  ·  SHOWCASE",
            10.,
            MUTED,
            [1., 0., 1., 0.],
            [-300., 26., -36., 40.],
            right(),
        );
        rule(
            world,
            overlay,
            [1., 0., 1., 0.],
            [-64., 44., -36., 45.],
            MINT,
        );
        let board = layout.area(world, overlay, [0., 0.5, 0., 0.5], [64., -214., 600., 206.]);
        rule(world, board, [0.; 4], [-28., 0., -27., 420.], RULE);
        rule(world, board, [0.; 4], [-29., 0., -26., 56.], MINT);
        diamond(world, board, [0.; 4], [5., 11.], 4., MINT);
        let kicker = layout.label(
            world,
            board,
            "",
            13.,
            MINT,
            [0., 0., 1., 0.],
            [18., 2., 0., 20.],
            left(),
        );
        let title = layout.headline(
            world,
            board,
            TITLE,
            100.,
            WHITE,
            [0., 0., 1., 0.],
            [-3., 18., 0., 126.],
            left(),
        );
        if let Some(settings) = world.get::<text::UiLabel>(title).and_then(|l| l.settings) {
            let s = world.get_mut::<text::UiLabelSettings>(settings).unwrap();
            s.shadow_color = [MINT[0], MINT[1], MINT[2], 0.16];
            s.shadow_size = 8.;
            s.shadow_offset = [0., 0.];
        }
        let tagline = layout.label(
            world,
            board,
            "",
            15.,
            SOFT,
            [0., 0., 1., 0.],
            [0., 130., 0., 152.],
            left(),
        );
        let section = layout.label(
            world,
            board,
            "",
            10.,
            MINT,
            [0., 0., 1., 0.],
            [0., 170., 0., 184.],
            left(),
        );
        rule(world, board, [0., 0., 1., 0.], [96., 177., 0., 178.], RULE);
        diamond(world, board, [0.; 4], [4., 204.], 3., AMBER);
        let briefing = layout.label(
            world,
            board,
            "",
            16.,
            WHITE,
            [0., 0., 1., 0.],
            [18., 193., 0., 215.],
            left(),
        );
        diamond(world, board, [0.; 4], [4., 232.], 3., AMBER);
        let briefing_2 = layout.label(
            world,
            board,
            "",
            16.,
            WHITE,
            [0., 0., 1., 0.],
            [18., 221., 0., 243.],
            left(),
        );
        let primary = layout.button(
            world,
            board,
            "Deploy",
            true,
            [0., 0., 0.55, 0.],
            [0., 268., -6., 320.],
        );
        let restart = layout.button(
            world,
            board,
            "Restart",
            false,
            [0.55, 0., 1., 0.],
            [6., 268., 0., 320.],
        );
        let systems_button = layout.button(
            world,
            board,
            "Systems",
            false,
            [0.55, 0., 1., 0.],
            [6., 268., 0., 320.],
        );
        let key_at = [1., 0.5, 1., 0.5];
        let chips = [
            layout.chip(
                world,
                primary,
                "ENTER",
                true,
                key_at,
                [-64., -10., -14., 10.],
            ),
            layout.chip(world, restart, "R", false, key_at, [-34., -10., -14., 10.]),
            layout.chip(
                world,
                systems_button,
                "F1",
                false,
                key_at,
                [-38., -10., -14., 10.],
            ),
        ];

        let roster_intel = layout.area(world, board, [0., 0., 1., 0.], [0., 348., 0., 420.]);
        layout.label(
            world,
            roster_intel,
            "HOSTILE SIGNATURES",
            10.,
            MINT,
            [0.; 4],
            [0., 0., 160., 14.],
            left(),
        );
        rule(
            world,
            roster_intel,
            [0., 0., 1., 0.],
            [140., 7., 0., 8.],
            RULE,
        );
        for (i, (kind, count)) in [
            (Kind::Sentinel, "4 UNITS"),
            (Kind::Skimmer, "4 UNITS"),
            (Kind::Lancer, "4 UNITS"),
            (Kind::Warden, "GUARDIAN"),
        ]
        .into_iter()
        .enumerate()
        {
            let [r, g, b] = kind.color();
            let x0 = i as f32 / 4.;
            let cell = layout.area(
                world,
                roster_intel,
                [x0, 0., x0 + 0.25, 0.],
                [0., 24., -8., 66.],
            );
            rule(
                world,
                cell,
                [0., 0., 1., 1.],
                [0.; 4],
                [r * 0.1, g * 0.1, b * 0.1, 0.55],
            );
            rule(
                world,
                cell,
                [0., 0., 0., 1.],
                [0., 0., 3., 0.],
                [r, g, b, 1.],
            );
            layout.headline(
                world,
                cell,
                &kind.model().to_uppercase(),
                18.,
                WHITE,
                [0., 0., 1., 0.],
                [12., 3., 0., 24.],
                left(),
            );
            layout.label(
                world,
                cell,
                count,
                10.,
                [r, g, b, 1.],
                [0., 0., 1., 0.],
                [12., 24., 0., 38.],
                left(),
            );
        }

        let keys = layout.area(world, overlay, [0., 1., 1., 1.], [64., -52., 0., -28.]);
        let mut x = 0.;
        for (key, action) in [
            ("W A S D", "Move"),
            ("Shift", "Sprint"),
            ("Space", "Jump"),
            ("Mouse", "Aim"),
            ("LMB / F", "Fire"),
            ("R", "Reload"),
            ("Esc", "Pause"),
        ] {
            let w = key.len() as f32 * 6.6 + 16.;
            layout.chip(world, keys, key, false, [0.; 4], [x, 2., x + w, 22.]);
            x += w + 8.;
            let w = action.len() as f32 * 7.2 + 22.;
            layout.label(
                world,
                keys,
                action,
                12.,
                MUTED,
                [0.; 4],
                [x, 0., x + w, 24.],
                left(),
            );
            x += w;
        }

        // Systems deck.
        let systems = layout.area(world, root, [0., 0., 1., 1.], [0.; 4]);
        fade(world, systems, 1, 150., SHADE, 0.55, 12);
        fade(world, systems, 3, 120., SHADE, 0.55, 12);
        let (systems_header, _) = plate(
            world,
            systems,
            [0.; 4],
            [24., 24., 404., 122.],
            Look::glass([0, 0, 14, 0]),
        );
        rule(
            world,
            systems_header,
            [0., 0., 0., 1.],
            [0., 0., 3., 0.],
            MINT,
        );
        layout.label(
            world,
            systems_header,
            "LUNA ENGINE  ·  PHYSICS",
            10.,
            MINT,
            [0., 0., 1., 0.],
            [19., 10., -17., 24.],
            left(),
        );
        layout.headline(
            world,
            systems_header,
            "SYSTEMS DECK",
            38.,
            WHITE,
            [0., 0., 1., 0.],
            [18., 22., -17., 66.],
            left(),
        );
        layout.label(
            world,
            systems_header,
            "RIGID BODIES  ·  JOINTS  ·  SOFT BODIES",
            11.,
            MUTED,
            [0., 0., 1., 0.],
            [19., 70., -9., 86.],
            left(),
        );
        let (deck_footer, _) = plate(
            world,
            systems,
            [0., 1., 0., 1.],
            [24., -84., 480., -24.],
            Look::glass([0, 14, 0, 0]),
        );
        let systems_return = layout.button(
            world,
            deck_footer,
            "Back to briefing",
            true,
            [0.; 4],
            [10., 10., 214., 50.],
        );
        layout.chip(
            world,
            systems_return,
            "ESC",
            true,
            key_at,
            [-46., -10., -12., 10.],
        );
        layout.label(
            world,
            deck_footer,
            "VEHICLE  ·  RAGDOLL  ·  STRANDS",
            11.,
            MUTED,
            [0., 0., 1., 1.],
            [230., 0., -14., 0.],
            left(),
        );
        let (telemetry, _) = plate(
            world,
            systems,
            [1., 0., 1., 0.],
            [-232., 24., -24., 176.],
            Look::glass([0, 0, 0, 12]),
        );
        diamond(world, telemetry, [0.; 4], [16., 16.], 3.5, RED);
        layout.label(
            world,
            telemetry,
            "ARCHIVED SENSOR FEED",
            10.,
            MUTED,
            [0., 0., 1., 0.],
            [26., 9., -10., 23.],
            left(),
        );
        let video = node(
            world,
            telemetry,
            "video_player",
            [0., 0., 1., 1.],
            [10., 30., -10., -10.],
        );
        brackets(world, video, 8., 1., MINT);
        let clip = load_path(world, crate::CLIP)?;
        let player = world.get_mut::<luna::luna_video::UiVideo>(video).unwrap();
        player.stream = Some(clip);
        player.expand = true;
        player.looping = true;
        player.playing = true;
        player.paused = true;

        // Killcam: letterboxed, the killer up top, the timeline and every viewpoint below.
        let review = layout.area(world, root, [0., 0., 1., 1.], [0.; 4]);
        let bar = rule(
            world,
            review,
            [0., 0., 1., 0.],
            [0., 0., 0., 58.],
            LETTERBOX,
        );
        rule(world, bar, [0., 1., 1., 1.], [0., -1., 0., 0.], RULE);
        rule(world, bar, [0., 1., 0., 1.], [24., -2., 120., 0.], AMBER);
        let review_rec = diamond(world, bar, [0., 0.5, 0., 0.5], [32., 0.], 4.5, RED);
        layout.headline(
            world,
            bar,
            "KILLCAM",
            26.,
            WHITE,
            [0., 0., 0., 1.],
            [46., 0., 200., 0.],
            left(),
        );
        let review_state = layout.label(
            world,
            bar,
            "",
            10.,
            AMBER,
            [0., 0., 0., 1.],
            [140., 2., 320., 0.],
            left(),
        );
        layout.label(
            world,
            bar,
            "ELIMINATED BY",
            10.,
            MUTED,
            [0.5, 0., 0.5, 0.],
            [-150., 8., 150., 22.],
            center(),
        );
        let review_killer = layout.headline(
            world,
            bar,
            "",
            24.,
            RED,
            [0.5, 0., 0.5, 0.],
            [-150., 20., 150., 50.],
            center(),
        );
        layout.label(
            world,
            bar,
            "TIME TO ELIMINATION",
            10.,
            MUTED,
            [1., 0., 1., 0.],
            [-220., 8., -28., 22.],
            right(),
        );
        let review_time = layout.headline(
            world,
            bar,
            "",
            24.,
            WHITE,
            [1., 0., 1., 0.],
            [-220., 20., -28., 50.],
            right(),
        );

        let (cap, _) = plate(
            world,
            review,
            [0.; 4],
            [24., 74., 344., 166.],
            Look::glass([0, 14, 0, 0]),
        );
        let review_stripe = rule(world, cap, [0., 0., 0., 1.], [0., 0., 4., 0.], MINT);
        layout.label(
            world,
            cap,
            "VIEWPOINT",
            10.,
            MUTED,
            [0.; 4],
            [20., 10., 140., 24.],
            left(),
        );
        let review_view = layout.label(
            world,
            cap,
            "",
            10.,
            MUTED,
            [1., 0., 1., 0.],
            [-140., 10., -18., 24.],
            right(),
        );
        let review_title = layout.headline(
            world,
            cap,
            "",
            40.,
            WHITE,
            [0., 0., 1., 0.],
            [19., 20., -18., 66.],
            left(),
        );
        let review_class = layout.label(
            world,
            cap,
            "",
            11.,
            SOFT,
            [0., 0., 1., 0.],
            [20., 66., -18., 82.],
            left(),
        );
        let review_status = layout.label(
            world,
            cap,
            "",
            11.,
            RED,
            [0., 0., 1., 0.],
            [20., 66., -18., 82.],
            right(),
        );

        let lower = rule(
            world,
            review,
            [0., 1., 1., 1.],
            [0., -214., 0., 0.],
            LETTERBOX,
        );
        rule(world, lower, [0., 0., 1., 0.], [0., 0., 0., 1.], RULE);
        rule(world, lower, [1., 0., 1., 0.], [-120., 0., -24., 2.], AMBER);
        let strip = layout.area(world, lower, [0., 0., 1., 1.], [24., 12., -24., -12.]);
        layout.label(
            world,
            strip,
            "TIMELINE",
            10.,
            MUTED,
            [0.; 4],
            [0., 0., 120., 14.],
            left(),
        );
        diamond(world, strip, [1., 0., 1., 0.], [-82., 7.], 3., RED);
        layout.label(
            world,
            strip,
            "ELIMINATION",
            10.,
            MUTED,
            [1., 0., 1., 0.],
            [-74., 0., 0., 14.],
            left(),
        );
        let slider_area = layout.area(world, strip, [0., 0., 1., 0.], [0., 18., 0., 48.]);
        let review_seek = node(world, slider_area, "hslider", [0., 0., 1., 1.], [0.; 4]);
        world.get_mut::<UiMouse>(review_seek).unwrap().cursor = 2;
        if let Some(slider) = world.get_mut::<range::UiRange>(review_seek) {
            slider.max = 1.0;
            slider.step = 0.0001;
        }
        let rail_style = |world: &mut Registry, color| {
            style::ThemeValue::StyleBox(Some(world.spawn((style::UiStyleBoxFlat {
                bg_color: color,
                content_margins: [0., 2., 0., 2.],
                ..style::UiStyleBoxFlat::default()
            },))))
        };
        let rail = rail_style(world, [0.62, 0.82, 0.86, 0.30]);
        let fill = rail_style(world, AMBER);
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
            std::array::from_fn(|_| rule(world, slider_area, [0.; 4], [-0.5, 3., 0.5, 10.], MUTED));
        let marker = rule(
            world,
            slider_area,
            [0.5, 0., 0.5, 1.],
            [-1., 0., 1., 0.],
            RED,
        );
        diamond(world, marker, [0.5, 0., 0.5, 0.], [0., 0.], 4., RED);
        let mut killer_tags = [root; ROSTER];
        let views = std::array::from_fn(|i| {
            let column = i % 7;
            let x0 = column as f32 / 7.0;
            let x1 = (column + 1) as f32 / 7.0;
            let y = 58. + (i / 7) as f32 * 40.;
            let button = layout.button(
                world,
                strip,
                &Kind::callsign(i),
                false,
                [x0, 0., x1, 0.],
                [3., y, -3., y + 34.],
            );
            let kind = Kind::of(i);
            let [r, g, b] = kind.color();
            let class = Kind::ALL.iter().position(|k| *k == kind).unwrap();
            let selected = style::ThemeValue::StyleBox(Some(layout.controls.classes[class]));
            style::set_overrides(
                world,
                button,
                [
                    ("pressed", selected),
                    ("hover_pressed", selected),
                    ("font", style::ThemeValue::Font(Some(layout.font))),
                    ("font_size", style::ThemeValue::FontSize(13)),
                ],
            )
            .expect("valid viewpoint styling");
            align(world, button, center());
            rule(
                world,
                button,
                [0., 1., 1., 1.],
                [8., -3., -8., -1.],
                [r, g, b, 0.9],
            );
            killer_tags[i] = diamond(world, button, [1., 0., 1., 0.], [-9., 9.], 3., RED);
            world.get_mut::<UiPressable>(button).unwrap().toggle_mode = true;
            button
        });
        let toggle = layout.button(
            world,
            strip,
            "Pause",
            false,
            [0., 1., 0., 1.],
            [3., -40., 163., 0.],
        );
        layout.chip(
            world,
            toggle,
            "SPACE",
            false,
            key_at,
            [-58., -10., -12., 10.],
        );
        layout.label(
            world,
            strip,
            "Tab  Next view     ·     ← →  Seek     ·     R  Restart",
            11.,
            MUTED,
            [0., 1., 1., 1.],
            [180., -40., -210., 0.],
            center(),
        );
        let redeploy = layout.button(
            world,
            strip,
            "Redeploy",
            true,
            [1., 1., 1., 1.],
            [-196., -40., -3., 0.],
        );
        layout.chip(
            world,
            redeploy,
            "ENTER",
            true,
            key_at,
            [-62., -10., -12., 10.],
        );
        Ok(Self {
            root,
            live,
            radar,
            markers,
            compass,
            compass_marks,
            bearing,
            health,
            shield_label,
            shield_accent,
            shield_segments,
            ammo,
            ammo_segments,
            weapon_label,
            mission,
            objective_segments,
            timer,
            crosshair,
            arms,
            hit,
            hit_strokes,
            reload,
            reload_label,
            reload_fill,
            damage,
            warning,
            warning_text,
            warning_style,
            eliminated,
            eliminated_text,
            eliminated_tag,
            overlay,
            board,
            kicker,
            title,
            tagline,
            section,
            briefing,
            briefing_2,
            roster_intel,
            keys,
            chips,
            primary,
            restart,
            systems_button,
            systems,
            systems_return,
            video,
            review,
            review_state,
            review_rec,
            review_killer,
            review_title,
            review_class,
            review_status,
            review_stripe,
            review_view,
            review_seek,
            review_time,
            ticks,
            marker,
            toggle,
            redeploy,
            views,
            killer_tags,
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
        let blink = (frame.elapsed / 16).is_multiple_of(2);
        show(world, self.live, render_live);
        show(world, self.review, replay);
        show(world, self.overlay, !render_live && !replay && !systems);
        show(world, self.systems, systems);
        if let Some(player) = world.get_mut::<luna::luna_video::UiVideo>(self.video) {
            player.paused = !systems;
        }

        let aiming = (playing || replay) && pilot.health > 0;
        show(world, self.crosshair, aiming);
        let gap = 5. + pilot.recoil as f32 * 1.3;
        for (arm, offsets) in self.arms.into_iter().zip([
            [-gap - 9., -2., -gap, 2.],
            [gap, -2., gap + 9., 2.],
            [-2., -gap - 9., 2., -gap],
            [-2., gap, 2., gap + 9.],
        ]) {
            place(world, arm, None, offsets);
        }
        show(world, self.hit, aiming && pilot.hit > 0);
        if pilot.hit > 0 {
            let kill = !replay
                && frame.last_eliminated.is_some()
                && frame.elapsed.saturating_sub(frame.last_eliminated_time) < HIT_FRAMES as usize;
            let spread = 8. + HIT_FRAMES.saturating_sub(pilot.hit) as f32 * 0.6;
            for ((stroke, ink), [sx, sy]) in
                self.hit_strokes
                    .into_iter()
                    .zip([[1., 1.], [-1., 1.], [-1., -1.], [1., -1.]])
            {
                let at = [sx * spread, sy * spread];
                place(world, stroke, None, [at[0], at[1], at[0], at[1]]);
                tint(world, ink, if kill { RED } else { WHITE });
            }
            let alpha = (pilot.hit as f32 / HIT_FRAMES as f32).min(1.).sqrt();
            fade_to(world, self.hit, alpha);
        }

        let critical =
            render_live && (player.health as f32) < CRITICAL * Kind::Operator.max_health() as f32;
        let flash = (pilot.damage as f32 / DAMAGE_FRAMES as f32).min(1.);
        let vignette = if critical {
            flash.max(if blink { 0.42 } else { 0.28 })
        } else {
            flash
        };
        show(
            world,
            self.damage,
            (playing || down || replay) && vignette > 0.,
        );
        fade_to(world, self.damage, vignette);

        if render_live {
            self.draw_live(world, game, width, critical, blink);
        } else if replay {
            self.draw_review(world, game, width);
        } else {
            self.draw_menu(world, mode, width);
        }
    }

    fn draw_live(
        &self,
        world: &mut Registry,
        game: &Match,
        width: f32,
        critical: bool,
        blink: bool,
    ) {
        let frame = game.visible();
        let down = game.mode == RelayStatus::DOWN;
        let player = frame.pilots[0];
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
        // One cell per drone in its class colour, or the Warden's health once it wakes.
        let warden = frame.pilots[BOSS].health as f32 / BOSS_HEALTH as f32 * OPPONENTS as f32;
        for (i, pip) in self.objective_segments.into_iter().enumerate() {
            let (lit, kind) = if frame.boss_active {
                (warden > i as f32, Kind::Warden)
            } else {
                (frame.pilots[i + 1].health > 0, Kind::of(i + 1))
            };
            let [r, g, b] = kind.color();
            paint(world, pip, if lit { [r, g, b, 1.] } else { TRACK });
        }
        let secs = frame.elapsed / HZ;
        set(
            world,
            self.timer,
            format!("{:02}:{:02}", secs / 60, secs % 60),
        );

        let heading = heading(player.yaw);
        set(
            world,
            self.bearing,
            format!("{:03}", (heading.to_degrees().round() as u32) % 360),
        );
        // Narrower, the compass plate would reach under the station map.
        show(world, self.compass, width >= 850.);
        for (i, mark) in self.compass_marks.into_iter().enumerate() {
            let bearing = i as f32 * TAU / COMPASS_MARKS as f32;
            let x = compass_offset(player.yaw, bearing, COMPASS_SCALE);
            place(world, mark, None, [x - 16., 0., x + 16., 0.]);
            let edge = (x.abs() / COMPASS_HALF).min(1.);
            fade_to(world, mark, 1. - edge * edge);
        }

        set(world, self.health, format!("{:03}", player.health));
        let shield = player.health as f32 / Kind::Operator.max_health() as f32;
        let shield_color = if critical { RED } else { MINT };
        fill_meter(world, self.shield_segments, shield, shield_color);
        tint(world, self.shield_accent, shield_color);
        set(
            world,
            self.shield_label,
            if critical {
                "SHIELD CRITICAL"
            } else {
                "SHIELD"
            },
        );
        recolor(
            world,
            self.shield_label,
            if critical && blink {
                WHITE
            } else {
                shield_color
            },
        );
        recolor(world, self.health, if critical { RED } else { WHITE });

        let reloading = frame.reload > 0;
        let low = frame.ammo <= RelayStatus::MAGAZINE / 4;
        set(world, self.ammo, format!("{:02}", frame.ammo));
        recolor(
            world,
            self.ammo,
            if reloading || low { AMBER } else { WHITE },
        );
        set(
            world,
            self.weapon_label,
            if reloading {
                "RECHARGING"
            } else {
                "PULSE EMITTER"
            },
        );
        let recharge = 1. - frame.reload as f32 / RELOAD as f32;
        let (magazine, color) = if reloading {
            (recharge, [AMBER[0], AMBER[1], AMBER[2], 0.55])
        } else {
            (frame.ammo as f32 / RelayStatus::MAGAZINE as f32, AMBER)
        };
        fill_meter(world, self.ammo_segments, magazine, color);
        show(world, self.reload, !down && (reloading || low));
        set(
            world,
            self.reload_label,
            if reloading {
                "RECHARGING"
            } else {
                "LOW CHARGE  ·  R"
            },
        );
        let fill = if reloading { recharge } else { 0. };
        place(world, self.reload_fill, Some([0., 0., fill, 1.]), [0.; 4]);

        let (warning, danger) = if down {
            ("OPERATOR DOWN", true)
        } else if frame.pilots[BOSS].charge > 0 {
            (
                "PULSE CHARGING  ·  MOVE BEYOND THE RING OR TAKE COVER",
                true,
            )
        } else if frame.pilots[9..BOSS].iter().any(|p| p.charge > 0) {
            ("LANCER LOCK  ·  BREAK LINE OF SIGHT", true)
        } else if frame.boss_active && frame.pilots[BOSS].health <= BOSS_HEALTH / 2 {
            ("WARDEN OVERDRIVE", false)
        } else if frame.boss_active {
            ("WARDEN ONLINE", false)
        } else {
            ("", false)
        };
        show(world, self.warning, !warning.is_empty());
        set(world, self.warning_text, warning);
        let half = warning.len() as f32 * 4.6 + 34.;
        // Below the station map when the window is too narrow to pass beside it.
        let top = if width >= 2. * (half + 230.) {
            138.
        } else {
            204.
        };
        place(world, self.warning, None, [-half, top, half, top + 28.]);
        let accent = if danger { RED } else { AMBER };
        let fill = [accent[0] * 0.4, accent[1] * 0.25, accent[2] * 0.2, 0.62];
        if world
            .get::<style::UiStyleBoxFlat>(self.warning_style)
            .is_some_and(|b| b.border_color != accent || b.bg_color != fill)
        {
            let b = world
                .get_mut::<style::UiStyleBoxFlat>(self.warning_style)
                .unwrap();
            b.border_color = accent;
            b.bg_color = fill;
        }

        let notice = frame
            .last_eliminated
            .filter(|_| frame.elapsed.saturating_sub(frame.last_eliminated_time) < NOTICE_FRAMES);
        show(world, self.eliminated, notice.is_some() && !down);
        if let Some(i) = notice {
            set(
                world,
                self.eliminated_text,
                Kind::callsign(i).to_uppercase(),
            );
            let [r, g, b] = Kind::of(i).color();
            tint(world, self.eliminated_tag, [r, g, b, 1.]);
            let light = |v: f32| v + (1. - v) * 0.35;
            recolor(
                world,
                self.eliminated_text,
                [light(r), light(g), light(b), 1.],
            );
        }

        show(world, self.radar, !down && width >= 730.);
        for (i, marker) in self.markers.iter().copied().enumerate() {
            let p = frame.pilots[i];
            let x = (p.position.x / 72.0 + 0.5).clamp(0.017, 0.983);
            let y = (p.position.z / 56.0 + 0.5).clamp(0.021, 0.979);
            let offsets = world.get::<UiPlace>(marker).unwrap().offsets;
            place(world, marker, Some([x, y, x, y]), offsets);
            show(
                world,
                marker,
                p.health > 0 && (i != BOSS || frame.boss_active),
            );
        }
        if let Some(t) = world.get::<UiTransform>(self.markers[0])
            && t.rotation != heading
        {
            world
                .get_mut::<UiTransform>(self.markers[0])
                .unwrap()
                .rotation = heading;
        }
    }

    fn draw_review(&self, world: &mut Registry, game: &Match, width: f32) {
        let pilot = game.visible().pilots[game.selected];
        let since = (game.index as isize - game.death_at as isize) as f32 / HZ as f32;
        set(world, self.review_time, format!("{since:+.1} s"));
        set(
            world,
            self.review_killer,
            Kind::callsign(game.killer).to_uppercase(),
        );
        let [r, g, b] = Kind::of(game.killer).color();
        recolor(world, self.review_killer, [r, g, b, 1.]);
        set(
            world,
            self.review_state,
            if game.playing { "PLAYBACK" } else { "PAUSED" },
        );
        show(
            world,
            self.review_rec,
            !game.playing || (game.index / 20).is_multiple_of(2),
        );

        let kind = Kind::of(game.selected);
        let [r, g, b] = kind.color();
        tint(world, self.review_stripe, [r, g, b, 1.]);
        set(world, self.review_title, Kind::callsign(game.selected));
        set(
            world,
            self.review_view,
            format!("{:02} / {ROSTER}", game.selected + 1),
        );
        set(world, self.review_class, role(kind));
        let offline = pilot.health == 0;
        set(
            world,
            self.review_status,
            if offline { "OFFLINE" } else { "ACTIVE" },
        );
        recolor(world, self.review_status, if offline { RED } else { MINT });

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
        place(
            world,
            self.marker,
            Some([death, 0., death, 1.]),
            [-1., 0., 1., 0.],
        );
        for (i, tick) in self.ticks.iter().copied().enumerate() {
            let second = i as isize - (REPLAY_TICKS as isize - 2);
            let frame = game.death_at as isize + second * HZ as isize;
            let x = frame as f32 / last as f32;
            show(world, tick, second != 0 && (0.0..=1.0).contains(&x));
            place(world, tick, Some([x, 0., x, 0.]), [-0.5, 3., 0.5, 10.]);
        }
        for (i, view) in self.views.iter().copied().enumerate() {
            if let Some(press) = world.get_mut::<UiPressable>(view) {
                press.pressed = game.selected == i;
            }
            show(world, self.killer_tags[i], i == game.killer);
        }
        keep_labels_in_bounds(world, self.views, width);
    }

    fn draw_menu(&self, world: &mut Registry, mode: u32, width: f32) {
        let (kicker, title, tagline, section, line1, line2, action) = match mode {
            RelayStatus::PAUSED => (
                "RELAY 09  ·  COOLANT STATION",
                "PAUSED",
                "The station holds its breath.",
                "STATUS",
                "Your operation is on hold.",
                "Press Esc or Enter to resume.",
                "Resume",
            ),
            RelayStatus::CLEAR => (
                "MISSION COMPLETE",
                "RELAY SECURE",
                "The station is yours, Operator.",
                "DEBRIEF",
                "All drones and the Warden are disabled.",
                "The coolant network is back online.",
                "New round",
            ),
            _ => (
                "RELAY 09  ·  COOLANT STATION",
                TITLE,
                "Every round is recorded. Replay any death from all 14 views.",
                "OBJECTIVES",
                "Clear the three drone squads.",
                "Disable the Warden beyond the reactor.",
                "Deploy",
            ),
        };
        set(world, self.kicker, kicker);
        set(world, self.title, title);
        set(world, self.tagline, tagline);
        set(world, self.section, section);
        set(world, self.briefing, line1);
        set(world, self.briefing_2, line2);
        set(world, self.primary, action);
        show(world, self.restart, mode == RelayStatus::PAUSED);
        show(world, self.systems_button, mode == RelayStatus::READY);
        show(world, self.roster_intel, mode == RelayStatus::READY);
        show(world, self.keys, width >= 860.);
        for chip in self.chips {
            show(world, chip, width >= 760.);
        }
        let gutter = if width >= 960. {
            64.
        } else if width >= 760. {
            36.
        } else {
            20.
        };
        let board_width = (width - gutter * 2.).clamp(275., 560.);
        let offsets = world.get::<UiPlace>(self.board).unwrap().offsets;
        place(
            world,
            self.board,
            None,
            [gutter, offsets[1], gutter + board_width, offsets[3]],
        );
        place(world, self.keys, None, [gutter, -52., 0., -28.]);
        if let Some(settings) = world
            .get::<text::UiLabel>(self.title)
            .and_then(|label| label.settings)
        {
            let size = (board_width * 0.178).clamp(44., 100.);
            if world
                .get::<text::UiLabelSettings>(settings)
                .is_some_and(|s| s.font_size != size)
            {
                world
                    .get_mut::<text::UiLabelSettings>(settings)
                    .unwrap()
                    .font_size = size;
            }
        }
    }
}

/// What each kind of pilot is, for the killcam's viewpoint card.
fn role(kind: Kind) -> &'static str {
    match kind {
        Kind::Operator => "OPERATOR  ·  YOU",
        Kind::Sentinel => "SENTINEL  ·  ASSAULT DRONE",
        Kind::Skimmer => "SKIMMER  ·  SHORT-RANGE RAIDER",
        Kind::Lancer => "LANCER  ·  CHARGED LANCE",
        Kind::Warden => "WARDEN  ·  STATION GUARDIAN",
    }
}

/// Compass bearing the pilot faces, clockwise from north (-Z) in radians, in 0..TAU.
fn heading(yaw: f32) -> f32 {
    let h = (-yaw).rem_euclid(TAU);
    if h >= TAU { 0. } else { h }
}

/// How far right of the compass centre a mark at `bearing` sits, for a pilot facing `yaw`.
fn compass_offset(yaw: f32, bearing: f32, pixels_per_radian: f32) -> f32 {
    let delta = (bearing - heading(yaw) + PI).rem_euclid(TAU) - PI;
    delta * pixels_per_radian
}

/// A row of `N` meter cells in `groups` equal groups with wider gaps between groups, each a
/// plate whose fill [`fill_meter`] or [`paint`] sets; returns the cells' style boxes.
fn pips<const N: usize>(
    world: &mut Registry,
    parent: Entity,
    anchors: [f32; 4],
    offsets: [f32; 4],
    groups: usize,
) -> [Entity; N] {
    let track = node(world, parent, "control", anchors, offsets);
    let per_group = N / groups;
    let units = N as f32 + (groups - 1) as f32 * 0.6;
    std::array::from_fn(|i| {
        let x0 = (i as f32 + (i / per_group) as f32 * 0.6) / units;
        let x1 = x0 + 1. / units;
        plate(
            world,
            track,
            [x0, 0., x1, 1.],
            [1., 0., -1., 0.],
            Look::solid(TRACK),
        )
        .1
    })
}

fn fill_meter<const N: usize>(
    world: &mut Registry,
    meter: [Entity; N],
    amount: f32,
    color: [f32; 4],
) {
    for (i, cell) in meter.into_iter().enumerate() {
        let lit = (amount * N as f32 - i as f32).clamp(0., 1.);
        let c = std::array::from_fn(|k| TRACK[k] + (color[k] - TRACK[k]) * lit);
        paint(world, cell, c);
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

/// Moves `e`, writing only what changed so an unmoved node is not laid out again.
fn place(world: &mut Registry, e: Entity, anchors: Option<[f32; 4]>, offsets: [f32; 4]) {
    let p = world.get::<UiPlace>(e).unwrap();
    if p.offsets != offsets || anchors.is_some_and(|a| a != p.anchors) {
        let p = world.get_mut::<UiPlace>(e).unwrap();
        p.offsets = offsets;
        if let Some(a) = anchors {
            p.anchors = a;
        }
    }
}

fn tint(world: &mut Registry, rect: Entity, color: [f32; 4]) {
    if world
        .get::<UiColorRect>(rect)
        .is_some_and(|r| r.color != color)
    {
        world.get_mut::<UiColorRect>(rect).unwrap().color = color;
    }
}

fn fade_to(world: &mut Registry, e: Entity, alpha: f32) {
    if world
        .get::<UiModulate>(e)
        .is_some_and(|m| m.color[3] != alpha)
    {
        world.get_mut::<UiModulate>(e).unwrap().color = [1., 1., 1., alpha];
    }
}

fn paint(world: &mut Registry, style: Entity, fill: [f32; 4]) {
    if world
        .get::<style::UiStyleBoxFlat>(style)
        .is_some_and(|b| b.bg_color != fill)
    {
        world
            .get_mut::<style::UiStyleBoxFlat>(style)
            .unwrap()
            .bg_color = fill;
    }
}

fn recolor(world: &mut Registry, label: Entity, color: [f32; 4]) {
    if let Some(settings) = world.get::<text::UiLabel>(label).and_then(|l| l.settings)
        && world
            .get::<text::UiLabelSettings>(settings)
            .is_some_and(|s| s.font_color != color)
    {
        world
            .get_mut::<text::UiLabelSettings>(settings)
            .unwrap()
            .font_color = color;
    }
}

fn align(world: &mut Registry, e: Entity, h_align: u8) {
    if let Some(label) = world.get_mut::<text::UiLabel>(e) {
        label.h_align = h_align;
    }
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

fn flat(world: &mut Registry, look: Look) -> Entity {
    world.spawn((style::UiStyleBoxFlat {
        bg_color: look.fill,
        border_color: look.edge,
        shadow_color: [0., 0.01, 0.02, 0.32],
        content_margins: [4.; 4],
        border_widths: [look.border; 4],
        corner_radii: look.cut,
        shadow_offset: [0., 3.],
        corner_detail: 1,
        shadow_size: look.shadow,
        draw_center: look.fill[3] > 0.,
        anti_aliasing: true,
        ..style::UiStyleBoxFlat::default()
    },))
}

/// A panel painted by `look`; returns the panel and its style box.
fn plate(
    world: &mut Registry,
    parent: Entity,
    anchors: [f32; 4],
    offsets: [f32; 4],
    look: Look,
) -> (Entity, Entity) {
    let e = node(world, parent, "panel", anchors, offsets);
    let b = flat(world, look);
    style::set_overrides(world, e, [("panel", style::ThemeValue::StyleBox(Some(b)))])
        .expect("valid panel styling");
    (e, b)
}

/// A square turned on its corner, `half` from centre to corner, centred `at` from its anchor.
fn diamond(
    world: &mut Registry,
    parent: Entity,
    anchors: [f32; 4],
    at: [f32; 2],
    half: f32,
    color: [f32; 4],
) -> Entity {
    let side = half * std::f32::consts::FRAC_1_SQRT_2;
    let e = rule(
        world,
        parent,
        anchors,
        [at[0] - side, at[1] - side, at[0] + side, at[1] + side],
        color,
    );
    world.insert(
        e,
        (UiTransform {
            rotation: FRAC_PI_4,
            pivot_ratio: [0.5; 2],
            ..UiTransform::default()
        },),
    );
    e
}

/// Corner brackets `size` long and `thickness` wide inside `parent`.
fn brackets(world: &mut Registry, parent: Entity, size: f32, thickness: f32, color: [f32; 4]) {
    for (x, y) in [(0., 0.), (1., 0.), (0., 1.), (1., 1.)] {
        let span = |anchor: f32, length: f32| {
            if anchor == 0. {
                [0., length]
            } else {
                [-length, 0.]
            }
        };
        let ([x0, x1], [y0, y1]) = (span(x, size), span(y, thickness));
        rule(world, parent, [x, y, x, y], [x0, y0, x1, y1], color);
        let ([x0, x1], [y0, y1]) = (span(x, thickness), span(y, size));
        rule(world, parent, [x, y, x, y], [x0, y0, x1, y1], color);
    }
}

/// A soft band along edge `edge` (left, top, right, bottom) of `parent`, `depth` deep and
/// `alpha` opaque at the edge, fading out over `steps` strips.
fn fade(
    world: &mut Registry,
    parent: Entity,
    edge: usize,
    depth: f32,
    color: [f32; 3],
    alpha: f32,
    steps: usize,
) {
    for k in 0..steps {
        // Whole-pixel strip edges, so neighbouring strips never overlap or leave a seam.
        let a = (k as f32 * depth / steps as f32).round();
        let b = ((k + 1) as f32 * depth / steps as f32).round();
        let t = 1. - (k as f32 + 0.5) / steps as f32;
        let c = [color[0], color[1], color[2], alpha * t.powf(2.)];
        let (anchors, offsets) = match edge {
            0 => ([0., 0., 0., 1.], [a, 0., b, 0.]),
            1 => ([0., 0., 1., 0.], [0., a, 0., b]),
            2 => ([1., 0., 1., 1.], [-b, 0., -a, 0.]),
            _ => ([0., 1., 1., 1.], [0., -b, 0., -a]),
        };
        rule(world, parent, anchors, offsets, c);
    }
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
            shadow_color: [0., 0.01, 0.02, 0.55],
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

    /// A key cap: `key` in a small bordered box, dark on a filled button when `on_fill`.
    fn chip(
        &self,
        world: &mut Registry,
        parent: Entity,
        key: &str,
        on_fill: bool,
        anchors: [f32; 4],
        offsets: [f32; 4],
    ) -> Entity {
        let (fill, edge, ink) = if on_fill {
            (
                [INK[0], INK[1], INK[2], 0.12],
                [INK[0], INK[1], INK[2], 0.55],
                INK,
            )
        } else {
            ([0.6, 0.8, 0.85, 0.08], [0.62, 0.82, 0.86, 0.45], SOFT)
        };
        let look = Look {
            fill,
            edge,
            border: 1,
            cut: [0, 0, 4, 0],
            ..Look::solid(fill)
        };
        let (e, _) = plate(world, parent, anchors, offsets, look);
        let label = self.label(world, e, key, 10., ink, [0., 0., 1., 1.], [0.; 4], center());
        if on_fill {
            let settings = world.get::<text::UiLabel>(label).unwrap().settings.unwrap();
            world
                .get_mut::<text::UiLabelSettings>(settings)
                .unwrap()
                .shadow_color = [0.; 4];
        }
        e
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
        let (base, hover, color) = if primary {
            (c.primary, c.primary_hover, INK)
        } else {
            (c.idle, c.hover, WHITE)
        };
        style::set_overrides(
            world,
            e,
            [
                ("normal", StyleBox(Some(base))),
                ("hover", StyleBox(Some(hover))),
                ("pressed", StyleBox(Some(c.primary))),
                ("hover_pressed", StyleBox(Some(c.primary_hover))),
                ("focus", StyleBox(Some(c.focus))),
                ("font", Font(Some(self.display))),
                ("font_size", FontSize(20)),
                ("font_color", Color(color)),
                ("font_focus_color", Color(color)),
                ("font_hover_color", Color(color)),
                ("font_pressed_color", Color(INK)),
                ("font_hover_pressed_color", Color(INK)),
            ],
        )
        .expect("valid button styling");
        set(world, e, caption);
        // Captions sit left, leaving the right end for a key cap.
        align(world, e, left());
        e
    }
}

impl Controls {
    fn new(world: &mut Registry) -> Self {
        let mut paint = |fill: [f32; 4], edge: [f32; 4], filled: bool| {
            let look = Look {
                fill,
                edge,
                border: 1,
                cut: [0, 10, 0, 10],
                ..Look::solid(fill)
            };
            let b = flat(world, look);
            let s = world.get_mut::<style::UiStyleBoxFlat>(b).unwrap();
            s.draw_center = filled;
            s.content_margins = [18., 4., 18., 4.];
            if !filled {
                s.expand_margins = [3.; 4];
            }
            b
        };
        let classes = Kind::ALL.map(|k| {
            let [r, g, b] = k.color();
            let tone = |v: f32| 0.25 + v * 0.7;
            paint([tone(r), tone(g), tone(b), 0.96], [r, g, b, 1.], true)
        });
        Self {
            idle: paint([0.03, 0.065, 0.08, 0.86], EDGE, true),
            hover: paint([0.08, 0.17, 0.19, 0.94], MINT, true),
            primary: paint(MINT, MINT, true),
            primary_hover: paint([0.70, 1.0, 0.93, 1.0], WHITE, true),
            focus: paint([0.; 4], WHITE, false),
            classes,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::{FRAC_PI_2, PI, TAU};

    use super::{compass_offset, heading};

    #[test]
    fn heading_turns_clockwise_from_north() {
        assert!(heading(0.0).abs() < 1e-5);
        // Yaw turns left: a quarter turn left faces west.
        assert!((heading(FRAC_PI_2) - 3.0 * FRAC_PI_2).abs() < 1e-5);
        assert!((heading(-FRAC_PI_2) - FRAC_PI_2).abs() < 1e-5);
        assert!((0.0..TAU).contains(&heading(5.0 * TAU + 0.1)));
    }

    #[test]
    fn compass_marks_sit_where_they_lie_relative_to_the_view() {
        // Facing north, east is a quarter turn to the right and west a quarter turn left.
        assert!((compass_offset(0.0, FRAC_PI_2, 100.0) - 100.0 * FRAC_PI_2).abs() < 1e-3);
        assert!((compass_offset(0.0, 3.0 * FRAC_PI_2, 100.0) + 100.0 * FRAC_PI_2).abs() < 1e-3);
        // Facing east, east is straight ahead and north a quarter turn left.
        assert!(compass_offset(-FRAC_PI_2, FRAC_PI_2, 100.0).abs() < 1e-3);
        assert!((compass_offset(-FRAC_PI_2, 0.0, 100.0) + 100.0 * FRAC_PI_2).abs() < 1e-3);
        // Marks wrap the short way round.
        assert!(compass_offset(0.0, PI - 0.01, 1.0) > 0.0);
        assert!(compass_offset(0.0, PI + 0.01, 1.0) < 0.0);
    }
}
