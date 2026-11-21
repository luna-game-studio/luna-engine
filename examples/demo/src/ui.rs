//! The demo's basic UI controls live in a scrollable panel on the right. The demo.ui
//! singleton's DemoUi names the widgets and their sections for tools.

mod kit;

use std::f32::consts::FRAC_PI_4;

use luna::luna_ecs::EventCursor;
use luna::luna_i18n::{LanguageChanged, Text, args, msg};
use luna::luna_renderer::{Camera, GpuTexture};
use luna::luna_scene::Transform;
use luna::luna_ui::text::{self, UiLabel, UiLabelSettings};
use luna::luna_ui::widgets::button::{UiButtonGroup, UiPressable, UiTextureButton, set_pressed};
use luna::luna_ui::widgets::menu::{add_item, menu_items};
use luna::luna_ui::widgets::range::{FILL_CLOCKWISE, UiProgress, UiRange, UiTextureProgress};
use luna::luna_ui::widgets::visuals;
use luna::luna_ui::{
    self, SIZE_EXPAND, SIZE_FILL, UiAspect, UiColorRect, UiFlow, UiGlobal, UiGrid, UiNinePatch,
    UiPlace, UiRect, UiRichText, UiScroll, UiSubViewportHost, UiTextEdit, UiTextureRect, UiWindow,
    draw, screen_root, set_scroll, set_size_flags, style, text_edit,
};
use luna::luna_video::UiVideo;
use luna::{
    Component, Entity, Module, ModuleContext, ModuleError, ModuleManifest, Registry, Stage,
    component,
};

/// Name of the module and of its singleton.
pub const DEMO_UI: &str = "demo.ui";
/// The picture and the font the rich text label shows, as `luna.assets` paths.
pub const PICTURE: &str = "checker.png";
pub const FONT: &str = "fonts/Inter_Regular.woff2";
/// Width of the panel in the screen's logical units.
const WIDTH: f32 = 340.0;
const MARGIN: f32 = 8.0;
/// Least width of a section; a wide panel puts sections side by side.
const SECTION: f32 = 300.0;
/// The clip the video player plays, an imported asset: 3 s of a test pattern, 120 × 68, Ogg
/// Theora.
pub const CLIP: &str = "video/clip.ogv";

component! {
    /// The demo panel and its named widgets, on the demo.ui singleton.
    #[derive(Default)]
    pub struct DemoUi {
        pub panel: Option<Entity>,
        pub language_button: Option<Entity>,
        pub language: Option<Entity>,
        pub button: Option<Entity>,
        pub check_box: Option<Entity>,
        pub slider: Option<Entity>,
        pub progress: Option<Entity>,
        pub line_edit: Option<Entity>,
        pub rich_text: Option<Entity>,
        pub rich_table: Option<Entity>,
        pub text_edit: Option<Entity>,
        pub sub_viewport: Option<Entity>,
        pub video: Option<Entity>,
        pub buttons: Option<Entity>,
        pub ranges: Option<Entity>,
        pub inputs: Option<Entity>,
        pub visuals: Option<Entity>,
        pub labels: Option<Entity>,
        pub containers: Option<Entity>,
        pub flow: Option<Entity>,
        pub scroll: Option<Entity>,
        pub compositions: Option<Entity>,
        pub level: Option<Entity>,
    }
}

/// The `demo.ui` module.
pub struct UiPanelModule;

impl Module for UiPanelModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(DEMO_UI, env!("CARGO_PKG_VERSION"))
            .docs_dir("examples/demo/docs/ui")
            .requires("luna.ui", "*")
            .requires(luna::luna_ui_kit::UI_KIT, "*")
            .requires("luna.platform", "*")
    }

    fn docs(&self) -> Vec<luna::luna_app::DocFile> {
        luna::luna_app::doc_files!("examples/demo/docs/ui")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let registry = ctx.registry();
        registry.register::<DemoUi>();
        kit::register(registry);
        let s = registry.singleton(DEMO_UI);
        let kept = registry.get::<DemoUi>(s).and_then(|d| d.panel);
        if !kept.is_some_and(|p| registry.contains(p)) {
            let ui = panel(registry).map_err(ModuleError::Failed)?;
            registry.insert(s, (ui,));
        }
        luna::luna_platform_module::set_title(registry, msg("demo.title"));
        let mut follow = Follow::default();
        let mut showcase = kit::Showcase::new(registry);
        ctx.add_system(Stage::Update, "demo.ui.language", move |w| {
            follow.run(w, s);
        });
        ctx.add_system(Stage::Update, "demo.ui.showcase", move |w| {
            showcase.update(w, s);
        });
        let mut painted = None;
        let draw = luna::luna_ecs::SystemDesc {
            exclusive: true,
            after: vec![luna_ui::LAYOUT.into()],
            before: vec![luna_ui::DRAW.into()],
            ..luna::luna_ecs::SystemDesc::new("demo.ui.level", Stage::PostUpdate)
        };
        ctx.system(draw, move |w, _: &mut luna::luna_ecs::QueryState<()>| {
            kit::draw_level(w, s, &mut painted);
        })?;
        Ok(())
    }
}

/// What `demo.ui.language` keeps between frames.
#[derive(Default)]
struct Follow {
    /// Read to the end of the `UiEvent` channel.
    picks: Option<EventCursor>,
    /// Read to the end of `LanguageChanged`; none before the first run.
    switches: Option<EventCursor>,
    /// The language of each item of the menu.
    tags: Vec<String>,
    shown: Option<String>,
}

impl Follow {
    /// The language menu's choice asks for that language. A language change, and the first run
    /// (a switch before it is not in the channel it starts reading), rebuild the text code built
    /// from messages (the flow's buttons). The menu lists the game's languages, and the active
    /// one by its tag when the game does not list it, and shows the active one.
    fn run(&mut self, registry: &mut Registry, s: Entity) {
        let Some(ui) = registry.get::<DemoUi>(s).copied() else {
            return;
        };
        let picks = (self.picks).get_or_insert_with(|| luna_ui::events::cursor(registry));
        let picked = luna_ui::events::read(registry, picks).unwrap_or_default();
        let selected = registry.intern("id_pressed").0;
        let pressed = registry.intern("pressed").0;
        for (ev, _) in picked {
            if ev.kind == pressed
                && ev.source == ui.language_button
                && let (Some(button), Some(menu)) = (ui.language_button, ui.language)
                && let (Some(rect), Some(global)) = (
                    registry.get::<UiRect>(button),
                    registry.get::<UiGlobal>(button),
                )
            {
                let [_, _, _, _, x, y] = global.xform;
                let [width, height] = rect.size;
                let _ = luna_ui::popup(registry, menu, [x, y + height, width, 1.0]);
            }
            if ev.kind == selected && ev.source == ui.language {
                let tag = usize::try_from(ev.i[0]).ok().and_then(|i| self.tags.get(i));
                if let Some(tag) = tag {
                    let _ = luna::luna_i18n::set_language(registry, tag);
                }
            }
        }
        let changed = match &mut self.switches {
            Some(c) => registry
                .read_events(c)
                .map_or(true, |mut e| e.next().is_some()),
            None => {
                let id = registry.channel_id(LanguageChanged::NAME);
                self.switches = id.map(|id| registry.channel_cursor(id));
                true
            }
        };
        if changed && let Some(flow) = ui.flow {
            let _ = flow_buttons(registry, flow);
        }
        let Some(menu) = ui.language else {
            return;
        };
        let active = luna::luna_i18n::language(registry);
        let mut tags = luna::luna_i18n::languages(registry);
        if !tags.contains(&active) {
            tags.push(active.clone());
        }
        if tags != self.tags {
            let _ = language_items(registry, menu, &tags);
            self.tags = tags;
        }
        if (changed || self.shown.as_deref() != Some(active.as_str()))
            && let Some(button) = ui.language_button
        {
            text::set_text(registry, button, language_name(registry, &active));
            self.shown = Some(active);
        }
    }
}

fn language_name(registry: &Registry, tag: &str) -> Text {
    if luna::luna_i18n::languages(registry)
        .iter()
        .any(|l| l == tag)
    {
        msg(format!("demo.language.{tag}")).into()
    } else {
        tag.into()
    }
}

fn language_items(registry: &mut Registry, menu: Entity, tags: &[String]) -> Result<(), String> {
    for item in menu_items(registry, menu) {
        registry.despawn(item);
    }
    for (i, tag) in tags.iter().enumerate() {
        add_item(registry, menu, language_name(registry, tag), i as i64)?;
    }
    Ok(())
}

/// The flow's buttons, one per word of `demo.containers.flow` in the active language, in place
/// of the ones it had.
fn flow_buttons(registry: &mut Registry, flow: Entity) -> Result<(), String> {
    for old in luna_ui::tree::children(registry, flow) {
        registry.despawn(old);
    }
    let words = luna::luna_i18n::text(registry, "demo.containers.flow", args! {});
    for word in words.split_whitespace() {
        add_text(registry, "button", flow, word)?;
    }
    Ok(())
}

/// Spawns `kind` last under `parent`.
fn add(registry: &mut Registry, kind: &str, parent: Entity) -> Result<Entity, String> {
    luna_ui::spawn(registry, kind, Some(parent))
}

/// Spawns `kind` under `parent` showing `s`.
fn add_text(
    registry: &mut Registry,
    kind: &str,
    parent: Entity,
    s: impl Into<Text>,
) -> Result<Entity, String> {
    let e = add(registry, kind, parent)?;
    text::set_text(registry, e, s);
    Ok(e)
}

fn min_size(registry: &mut Registry, e: Entity, size: [f32; 2]) {
    if let Some(p) = registry.get_mut::<UiPlace>(e) {
        p.min_size = size;
    }
}

fn fill(registry: &mut Registry, e: Entity, axis: usize) -> Result<(), String> {
    set_size_flags(registry, e, axis, SIZE_FILL | SIZE_EXPAND)
}

/// A titled box of widgets in the panel.
fn section(
    registry: &mut Registry,
    page: Entity,
    title: impl Into<Text>,
) -> Result<Entity, String> {
    let s = add(registry, "vbox", page)?;
    min_size(registry, s, [SECTION, 0.0]);
    fill(registry, s, 0)?;
    add_text(registry, "label", s, title)?;
    Ok(s)
}

/// A `size` × `size` texture of `cells` × `cells` squares in colours `a` and `b`.
fn checker(registry: &mut Registry, size: u32, cells: u32, a: [u8; 4], b: [u8; 4]) -> Entity {
    let cell = size / cells;
    let rgba = (0..size * size)
        .flat_map(|i| match (i % size / cell + i / size / cell) % 2 {
            0 => a,
            _ => b,
        })
        .collect();
    draw::spawn_texture(registry, size, size, rgba)
}

/// Builds the panel on the screen root.
fn panel(registry: &mut Registry) -> Result<DemoUi, String> {
    let root = screen_root(registry).ok_or("no screen root")?;
    let panel = add(registry, "panel_container", root)?;
    // Along the right edge, `WIDTH` wide, `MARGIN` from the screen's edges; wider text (a longer
    // language) widens it leftward, so it stays on the screen.
    let place = registry.get_mut::<UiPlace>(panel).unwrap();
    place.anchors = [1.0, 0.0, 1.0, 1.0];
    place.offsets = [-WIDTH - MARGIN, MARGIN, -MARGIN, -MARGIN];
    place.grow[0] = luna_ui::GROW_BEGIN;
    let body = add(registry, "vbox", panel)?;
    add_text(registry, "label", body, msg("demo.panel.title"))?;
    let row = add(registry, "hbox", body)?;
    add_text(registry, "label", row, msg("demo.language"))?;
    let language_button = add(registry, "button", row)?;
    let language = luna_ui::spawn(registry, "popup_menu", None)?;
    registry.get_mut::<UiWindow>(language).unwrap().owner = Some(language_button);
    let scroll = add(registry, "scroll_container", body)?;
    fill(registry, scroll, 1)?;
    registry
        .get_mut::<UiScroll>(scroll)
        .unwrap()
        .horizontal_mode = luna_ui::SCROLL_MODE_DISABLED;
    let flow = add(registry, "hflow", scroll)?;
    fill(registry, flow, 0)?;
    let mut ui = DemoUi {
        panel: Some(panel),
        language_button: Some(language_button),
        language: Some(language),
        ..DemoUi::default()
    };
    let light = [200, 200, 210, 255];
    let dark = [70, 80, 100, 255];
    let tex = checker(registry, 64, 8, light, dark);

    controls(registry, &mut ui, flow, tex)?;
    statics(registry, &mut ui, flow, tex)?;
    layout(registry, &mut ui, flow)?;
    texts(registry, &mut ui, flow)?;
    views(registry, &mut ui, flow)?;
    kit::showcase(registry, &mut ui, flow)?;
    Ok(ui)
}

fn controls(
    registry: &mut Registry,
    ui: &mut DemoUi,
    page: Entity,
    tex: Entity,
) -> Result<(), String> {
    let s = section(registry, page, msg("demo.controls.buttons"))?;
    ui.buttons = Some(s);
    ui.button = Some(add_text(registry, "button", s, msg("demo.controls.press"))?);
    let check_box = msg("demo.controls.check_box");
    ui.check_box = Some(add_text(registry, "check_box", s, check_box)?);
    let on = add_text(
        registry,
        "check_button",
        s,
        msg("demo.controls.check_button"),
    )?;
    set_pressed(registry, on, true);
    add_text(registry, "link_button", s, msg("demo.controls.link"))?;
    let row = add(registry, "hbox", s)?;
    let group = registry.spawn((UiButtonGroup::default(),));
    for (i, name) in ["low", "mid", "high"].into_iter().enumerate() {
        let r = add_text(
            registry,
            "check_box",
            row,
            msg(format!("demo.controls.{name}")),
        )?;
        registry.get_mut::<UiPressable>(r).unwrap().group = Some(group);
        if i == 1 {
            set_pressed(registry, r, true);
        }
    }
    let pressed = checker(registry, 32, 4, [255, 200, 80, 255], [120, 80, 20, 255]);
    let tb = add(registry, "texture_button", row)?;
    let b = registry.get_mut::<UiTextureButton>(tb).unwrap();
    (b.normal, b.hover, b.pressed) = (Some(tex), Some(pressed), Some(pressed));
    min_size(registry, tb, [32.0, 32.0]);

    let s = section(registry, page, msg("demo.controls.fields"))?;
    ui.inputs = Some(s);
    // A text field's message is its placeholder; what the player types is never translated.
    let line_edit = add_text(registry, "line_edit", s, msg("demo.controls.type_here"))?;
    ui.line_edit = Some(line_edit);

    let s = section(registry, page, msg("demo.controls.ranges"))?;
    ui.ranges = Some(s);
    let slider = add(registry, "hslider", s)?;
    registry.get_mut::<UiRange>(slider).unwrap().value = 40.0;
    let progress = add(registry, "progress_bar", s)?;
    registry.get_mut::<UiRange>(progress).unwrap().share = Some(slider);
    let waiting = add(registry, "progress_bar", s)?;
    registry
        .get_mut::<UiProgress>(waiting)
        .unwrap()
        .indeterminate = true;
    let bar = add(registry, "hscroll_bar", s)?;
    let r = registry.get_mut::<UiRange>(bar).unwrap();
    (r.page, r.value) = (25.0, 30.0);
    let row = add(registry, "hbox", s)?;
    let v = add(registry, "vslider", row)?;
    registry.get_mut::<UiRange>(v).unwrap().value = 70.0;
    min_size(registry, v, [0.0, 96.0]);
    let vb = add(registry, "vscroll_bar", row)?;
    registry.get_mut::<UiRange>(vb).unwrap().page = 40.0;
    let ring = add(registry, "texture_progress_bar", row)?;
    let fg = checker(registry, 64, 2, [90, 200, 120, 255], [40, 150, 90, 255]);
    let t = registry.get_mut::<UiTextureProgress>(ring).unwrap();
    (t.under, t.progress, t.fill_mode) = (Some(tex), Some(fg), FILL_CLOCKWISE);
    registry.get_mut::<UiRange>(ring).unwrap().value = 65.0;
    ui.slider = Some(slider);
    ui.progress = Some(progress);
    Ok(())
}

fn statics(
    registry: &mut Registry,
    ui: &mut DemoUi,
    page: Entity,
    tex: Entity,
) -> Result<(), String> {
    let s = section(registry, page, msg("demo.static.widgets"))?;
    ui.visuals = Some(s);
    let row = add(registry, "hbox", s)?;
    let c = add(registry, "color_rect", row)?;
    registry.get_mut::<UiColorRect>(c).unwrap().color = [0.2, 0.6, 1.0, 1.0];
    let p = add(registry, "panel", row)?;
    add(registry, "vseparator", row)?;
    let t = add(registry, "texture_rect", row)?;
    *registry.get_mut::<UiTextureRect>(t).unwrap() = UiTextureRect {
        texture: Some(tex),
        expand_mode: visuals::EXPAND_IGNORE_SIZE,
        stretch_mode: visuals::STRETCH_SCALE,
        ..Default::default()
    };
    let n = add(registry, "nine_patch_rect", row)?;
    let nine = registry.get_mut::<UiNinePatch>(n).unwrap();
    (nine.texture, nine.patch_margins) = (Some(tex), [16; 4]);
    nine.axis_stretch = [style::AXIS_TILE; 2];
    for e in [c, p, t] {
        min_size(registry, e, [48.0, 48.0]);
    }
    min_size(registry, n, [80.0, 48.0]);
    add(registry, "hseparator", s)?;

    let s = section(registry, page, msg("demo.static.labels"))?;
    ui.labels = Some(s);
    let wrapped = add_text(registry, "label", s, msg("demo.static.wrapped"))?;
    let look = registry.spawn((UiLabelSettings {
        outline_size: 3.0,
        outline_color: [0.1, 0.1, 0.3, 1.0],
        shadow_color: [0.0, 0.0, 0.0, 0.6],
        shadow_offset: [2.0, 2.0],
        font_size: 18.0,
        ..Default::default()
    },));
    let l = registry.get_mut::<UiLabel>(wrapped).unwrap();
    (l.autowrap, l.settings) = (text::AUTOWRAP_WORD_SMART, Some(look));
    let cut = add_text(registry, "label", s, msg("demo.static.cut"))?;
    registry.get_mut::<UiLabel>(cut).unwrap().overrun = text::OVERRUN_TRIM_ELLIPSIS;
    registry.get_mut::<UiLabel>(cut).unwrap().clip_text = true;
    min_size(registry, cut, [1.0, 0.0]);

    let s = section(registry, page, msg("demo.containers"))?;
    ui.containers = Some(s);
    let margin = add(registry, "margin", s)?;
    for side in ["margin_left", "margin_top", "margin_right", "margin_bottom"] {
        style::set_override(registry, margin, side, style::ThemeValue::Constant(8))?;
    }
    let boxed = add(registry, "panel_container", margin)?;
    let grid = add(registry, "grid", boxed)?;
    registry.get_mut::<UiGrid>(grid).unwrap().columns = 3;
    for i in 0..6 {
        let label = msg("demo.containers.grid_button").with(args! { index: i });
        add_text(registry, "button", grid, label)?;
    }
    let flow = add(registry, "hflow", s)?;
    registry.get_mut::<UiFlow>(flow).unwrap().alignment = 1;
    flow_buttons(registry, flow)?;
    ui.flow = Some(flow);
    let aspect = add(registry, "aspect", s)?;
    registry.get_mut::<UiAspect>(aspect).unwrap().ratio = 2.0;
    min_size(registry, aspect, [0.0, 60.0]);
    let wide = add(registry, "color_rect", aspect)?;
    registry.get_mut::<UiColorRect>(wide).unwrap().color = [0.9, 0.5, 0.2, 1.0];
    Ok(())
}

fn layout(registry: &mut Registry, ui: &mut DemoUi, page: Entity) -> Result<(), String> {
    let s = section(registry, page, msg("demo.layout.scroll"))?;
    ui.scroll = Some(s);
    let sc = add(registry, "scroll_container", s)?;
    min_size(registry, sc, [0.0, 110.0]);
    let inner = add(registry, "vbox", sc)?;
    for i in 0..12 {
        let row = msg("demo.layout.row").with(args! { index: i });
        add_text(registry, "label", inner, row)?;
    }
    set_scroll(registry, sc, 1, 60)?;

    Ok(())
}

fn texts(registry: &mut Registry, ui: &mut DemoUi, page: Entity) -> Result<(), String> {
    let s = section(registry, page, msg("demo.texts.rich"))?;
    let rich_text = add(registry, "rich_text_label", s)?;
    registry.get_mut::<UiRichText>(rich_text).unwrap().bbcode = true;
    min_size(registry, rich_text, [0.0, 120.0]);
    // Its message names `PICTURE` and `FONT`.
    text::set_text(registry, rich_text, msg("demo.rich_text"));
    ui.rich_text = Some(rich_text);
    let table = add(registry, "rich_text_label", s)?;
    registry.get_mut::<UiRichText>(table).unwrap().bbcode = true;
    min_size(registry, table, [0.0, 110.0]);
    text::set_text(registry, table, msg("demo.rich_table"));
    ui.rich_table = Some(table);

    let s = section(registry, page, msg("demo.texts.text_edit"))?;
    let text_edit_e = add(registry, "text_edit", s)?;
    min_size(registry, text_edit_e, [0.0, 90.0]);
    text_edit(registry, text_edit_e, |t| {
        t.set_text("A text edit with a selection\nand carets on\nseveral lines.");
        t.select((0, 2), (0, 11), 0);
        t.add_caret(1, 4);
        t.add_caret(2, 7);
    });
    registry
        .get_mut::<UiTextEdit>(text_edit_e)
        .unwrap()
        .caret_force_displayed = true;
    ui.text_edit = Some(text_edit_e);

    Ok(())
}

fn views(registry: &mut Registry, ui: &mut DemoUi, page: Entity) -> Result<(), String> {
    let s = section(registry, page, msg("demo.views.sub_viewport"))?;
    let target = registry.spawn((GpuTexture {
        width: 320,
        height: 180,
        format: GpuTexture::RGBA8,
        usage: GpuTexture::RENDER_TARGET | GpuTexture::SAMPLED,
    },));
    // From the side and above, looking at the pyramid.
    let turn = glam::Quat::from_rotation_y(FRAC_PI_4) * glam::Quat::from_rotation_x(-0.25);
    let pose = Transform {
        rotation: turn.to_array(),
        ..Transform::from_translation([14.0, 7.0, 14.0])
    };
    let camera = Camera {
        target: Some(target),
        ..Camera::default()
    };
    registry.spawn((pose, camera));
    let host = add(registry, "sub_viewport_container", s)?;
    let h = registry.get_mut::<UiSubViewportHost>(host).unwrap();
    (h.root, h.stretch) = (Some(target), true);
    min_size(registry, host, [SECTION, 168.0]);
    ui.sub_viewport = Some(host);

    let s = section(registry, page, msg("demo.views.video"))?;
    let video = add(registry, "video_player", s)?;
    // Its stream is the clip's asset, which the App points it at once the clip is imported.
    let v = registry.get_mut::<UiVideo>(video).unwrap();
    (v.playing, v.looping, v.expand) = (true, true, true);
    min_size(registry, video, [240.0, 136.0]);
    ui.video = Some(video);

    Ok(())
}
