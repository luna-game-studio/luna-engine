//! What rich text labels draw, on the null backend: underlines and strikethroughs over the
//! text, highlight boxes behind and in front of it, images and rules, outlines, drop caps,
//! table cells, the built-in effects over time, custom effects through the `fx` blob and
//! layout in the background.

use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{Entity, QueryState, Registry, Stage, SystemDesc};
use luna_renderer::{
    Backend, PrimKind, RendererConfig, RendererModule, Target, UiDrawData, UiPrim, unpack_color,
};
use luna_text::rich::ImageItem;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

const WHITE: [f32; 4] = [1.0; 4];
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];

fn config() -> RendererModule {
    RendererModule::new(RendererConfig {
        target: Target::Offscreen {
            width: 300,
            height: 300,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    })
}

/// A test app drawing a 300 × 300 screen, and a BBCode rich text label filling 280 × 200 of it.
fn scene(text: &str) -> (UiTestApp, Entity) {
    let mut ui = UiTestApp::new();
    ui.app.add_module(config()).unwrap();
    set_screen_size(ui.registry(), [300.0; 2], 1.0);
    rich_in(ui, text)
}

fn rich_in(mut ui: UiTestApp, text: &str) -> (UiTestApp, Entity) {
    let root = ui.root;
    let e = ui.spawn("rich_text_label", root);
    ui.get_mut::<UiRichText>(e).bbcode = true;
    set_size(ui.registry(), e, [280.0, 200.0], false).unwrap();
    text::set_text(ui.registry(), e, text);
    ui.step();
    ui.step();
    (ui, e)
}

/// The drawn primitives, back to front.
fn prims(ui: &mut UiTestApp) -> Vec<UiPrim> {
    let root = screen_root(ui.registry()).unwrap();
    let d = UiDrawData::read(&ui.app.registry, root);
    d.order.iter().map(|&i| d.prims[i as usize]).collect()
}

fn kind(p: &UiPrim) -> u32 {
    p.kind_flags & 0xff
}

fn is(p: &UiPrim, k: PrimKind) -> bool {
    kind(p) == k as u32
}

fn color(p: &UiPrim) -> [f32; 4] {
    unpack_color(p.c0).map(|c| (c * 100.0).round() / 100.0)
}

fn glyphs(ui: &mut UiTestApp) -> Vec<UiPrim> {
    prims(ui)
        .into_iter()
        .filter(|p| is(p, PrimKind::GlyphGray))
        .collect()
}

#[test]
fn underlines_and_strikethroughs_draw_over_the_text_at_the_theme_alpha() {
    let (mut ui, _) = scene("[u]ab[/u] [s]cd[/s] [u color=red]ef[/u]");
    let ps = prims(&mut ui);
    let lines: Vec<(usize, [f32; 4])> = (ps.iter().enumerate())
        .filter(|(_, p)| is(p, PrimKind::Line))
        .map(|(i, p)| (i, color(p)))
        .collect();
    let half = [1.0, 1.0, 1.0, 0.5];
    let colors: Vec<_> = lines.iter().map(|l| l.1).collect();
    assert_eq!(
        colors,
        vec![half, RED, half],
        "underlines, then the strikethrough"
    );
    let last_glyph = ps.iter().rposition(|p| is(p, PrimKind::GlyphGray)).unwrap();
    assert!(lines[0].0 > last_glyph, "decorations go over the glyphs");
    let (under, strike) = (ps[lines[0].0], ps[lines[2].0]);
    assert!(
        strike.rect[1] < under.rect[1],
        "the strikethrough is above the underline"
    );
}

#[test]
fn bgcolor_boxes_draw_behind_the_text_and_fgcolor_boxes_over_it() {
    let (mut ui, _) = scene("[bgcolor=red]ab[/bgcolor] [fgcolor=blue]cd[/fgcolor]");
    let ps = prims(&mut ui);
    let at = |c: [f32; 4]| {
        ps.iter()
            .position(|p| is(p, PrimKind::Box) && color(p) == c)
    };
    let first_glyph = ps.iter().position(|p| is(p, PrimKind::GlyphGray)).unwrap();
    let last_glyph = ps.iter().rposition(|p| is(p, PrimKind::GlyphGray)).unwrap();
    assert!(at(RED).unwrap() < first_glyph);
    assert!(at(BLUE).unwrap() > last_glyph);
    // Boxes reach the highlight padding (3) past the run on each side.
    let red = ps[at(RED).unwrap()];
    assert_eq!(red.rect[0], -3.0);
}

#[test]
fn outlines_draw_before_the_fill_in_the_outline_colour() {
    let (mut ui, _) = scene("[outline_size=3][outline_color=red]o[/outline_color][/outline_size]");
    let colors: Vec<_> = glyphs(&mut ui).iter().map(color).collect();
    assert_eq!(colors, vec![RED, WHITE]);
}

#[test]
fn images_and_rules_draw_their_textures_in_their_rects() {
    let (mut ui, e) = scene("[hr]");
    let tex = draw::spawn_texture(ui.registry(), 4, 2, vec![255; 32]);
    rich_text_edit(ui.registry(), e, |d| {
        d.add_newline();
        d.add_image(ImageItem {
            image: tex.to_bits(),
            texture_size: [4.0, 2.0],
            width: 40.0,
            color: GREEN,
            ..ImageItem::default()
        });
    })
    .unwrap();
    ui.step();
    let images: Vec<UiPrim> = (prims(&mut ui).into_iter())
        .filter(|p| is(p, PrimKind::Image))
        .collect();
    assert_eq!(images.len(), 2);
    // The rule is 90 % of the line wide, 2 high, centred.
    let rule = images[0];
    assert_eq!((rule.rect[2], rule.rect[3]), (252.0, 2.0));
    assert_eq!(rule.rect[0], 14.0);
    let image = images[1];
    assert_eq!((image.rect[2], image.rect[3]), (40.0, 20.0));
    assert_eq!(color(&image), GREEN);
}

#[test]
fn a_drop_cap_draws_large_before_the_lines_beside_it() {
    let text = "[dropcap font_size=60 color=red]W[/dropcap]ell, the lines beside a drop cap \
                start after it and wrap around it.";
    let (mut ui, _) = scene(text);
    let gs = glyphs(&mut ui);
    assert_eq!(color(&gs[0]), RED);
    assert!(gs[0].rect[3] > 2.0 * gs[1].rect[3], "the drop cap is large");
    assert!(gs[1].rect[0] > 40.0, "the text starts after it");
}

#[test]
fn table_cells_draw_their_backgrounds_and_borders() {
    let text = "[table=2][cell bg=red border=blue]a[/cell][cell]b[/cell][/table]";
    let (mut ui, _) = scene(text);
    let ps = prims(&mut ui);
    let fill = ps.iter().find(|p| is(p, PrimKind::Box) && color(p) == RED);
    let fill = fill.expect("the first cell's background");
    let border = ps
        .iter()
        .find(|p| is(p, PrimKind::Box) && unpack_color(p.c1) == BLUE);
    assert_eq!(border.expect("the first cell's border").rect, fill.rect);
    let gs = glyphs(&mut ui);
    let a = gs[0];
    assert!(fill.rect[0] <= a.rect[0] && a.rect[0] < fill.rect[0] + fill.rect[2]);
    assert!(
        gs[1].rect[0] > fill.rect[0] + fill.rect[2],
        "b is in the second column"
    );
}

#[test]
fn waves_move_glyphs_with_time_and_fades_thin_them_out() {
    let (mut ui, _) = scene("[wave amp=100 freq=4]abc[/wave] [fade start=1 length=4]defgh[/fade]");
    let ys = |ui: &mut UiTestApp| glyphs(ui).iter().map(|g| g.rect[1]).collect::<Vec<_>>();
    let before = ys(&mut ui);
    ui.advance(0.25);
    let after = ys(&mut ui);
    assert_ne!(before[..3], after[..3], "the wave moved");
    assert_eq!(before[3..], after[3..], "the rest stays");
    let alpha: Vec<f32> = glyphs(&mut ui)[3..].iter().map(|g| color(g)[3]).collect();
    // From the fade's second character on, a quarter less each.
    assert_eq!(alpha, vec![1.0, 1.0, 0.75, 0.5, 0.25]);
}

#[test]
fn rainbows_and_pulses_change_colours_over_time() {
    let (mut ui, _) = scene("[rainbow]ab[/rainbow][pulse color=red freq=2]c[/pulse]");
    let colors = |ui: &mut UiTestApp| glyphs(ui).iter().map(color).collect::<Vec<_>>();
    let before = colors(&mut ui);
    assert_ne!(before[0], WHITE);
    ui.advance(0.2);
    let after = colors(&mut ui);
    assert_ne!(before[0], after[0]);
    assert_ne!(before[2], after[2]);
}

/// Lifts every glyph of a custom effect by 10 and paints it green, as an effect's module does
/// between layout and drawing.
struct Lift;

impl Module for Lift {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("test.lift", "0.1.0")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let desc = SystemDesc {
            exclusive: true,
            after: vec![LAYOUT.into()],
            before: vec![DRAW.into()],
            ..SystemDesc::new("test.lift", Stage::PostUpdate)
        };
        ctx.system(desc, |w: &mut Registry, _: &mut QueryState<()>| {
            let id = w.register_blob(RICH_FX_BLOB);
            let mut labels = vec![];
            w.query::<(Entity, &UiRichText)>()
                .for_each(w, |(e, _)| labels.push(e));
            for e in labels {
                let Some(bytes) = w.blob(e, id) else { continue };
                let mut fx: Vec<RichFxGlyph> = bytemuck::pod_collect_to_vec(bytes);
                for g in &mut fx {
                    g.offset[1] -= 10.0;
                    g.color = GREEN;
                }
                w.set_blob(e, id, bytemuck::cast_slice(&fx).to_vec());
            }
        })?;
        Ok(())
    }
}

#[test]
fn custom_effects_change_their_glyphs_through_the_fx_blob() {
    let mut ui = UiTestApp::new();
    ui.app.add_module(config()).unwrap();
    ui.app.add_module(Lift).unwrap();
    set_screen_size(ui.registry(), [300.0; 2], 1.0);
    let name = ui.registry().intern("lift").0;
    ui.registry().spawn((UiTextEffect { name },));
    let (mut ui, e) = rich_in(ui, "a[lift strength=2]b[/lift][nothing]c[/nothing]");
    assert_eq!(
        rich_text_parsed_text(ui.registry(), e).unwrap(),
        "ab[nothing]c[/nothing]",
        "only effects that exist are tags"
    );
    let gs = glyphs(&mut ui);
    assert_eq!(color(&gs[0]), WHITE);
    assert_eq!(color(&gs[1]), GREEN);
    let id = ui.registry().register_blob(RICH_FX_BLOB);
    let fx: Vec<RichFxGlyph> = bytemuck::pod_collect_to_vec(ui.registry().blob(e, id).unwrap());
    assert_eq!(fx.len(), 1);
    assert_eq!((fx[0].range, fx[0].relative_index), ([1, 2], 0));
    let env = ui.registry().register_blob(RICH_FX_ENV_BLOB);
    let env = String::from_utf8(ui.registry().blob(e, env).unwrap().to_vec()).unwrap();
    assert!(env.ends_with("\tstrength=2\n"), "{env:?}");
    // Raised 10 above the glyph before it, which shares its baseline.
    let base = |g: &UiPrim| g.rect[1] + g.rect[3];
    assert!((base(&gs[0]) - base(&gs[1]) - 10.0).abs() < 1.5);
}

#[test]
fn background_layout_spreads_over_frames_then_finishes() {
    let text: Vec<String> = (0..1500).map(|i| format!("paragraph {i}")).collect();
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let e = ui.spawn("rich_text_label", root);
    ui.get_mut::<UiRichText>(e).threaded = true;
    set_size(ui.registry(), e, [280.0, 200.0], false).unwrap();
    text::set_text(ui.registry(), e, &text.join("\n"));
    ui.step();
    let first = ui.get::<UiRichTextState>(e).loaded;
    assert!(first > 0.0 && first < 1.0, "{first}");
    assert!(ui.take(&["finished"]).is_empty());
    let mut frames = 1;
    while ui.get::<UiRichTextState>(e).loaded < 1.0 {
        ui.step();
        frames += 1;
        assert!(frames < 100);
    }
    assert!(frames > 2);
    assert_eq!(ui.take(&["finished"]).len(), 1);
    assert_eq!(ui.get::<UiRichTextState>(e).paragraphs, 1500);
}
