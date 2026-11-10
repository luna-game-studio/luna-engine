//! Tree geometry, parts, input and drawing.
//!
//! Before each layout `sync` keeps a tree's parts, measures its rows and columns (Godot's cell
//! minimums, row heights and column widths) into `UiTree::content` and places the parts; after
//! it `after_layout` shows the scroll bars the content needs, applies a pending scroll and
//! places the parts again for the new size. The parts are the scroll bars, a clipping
//! `content` control below the column titles that holds one label per shown cell text, and a
//! label per column title. `paint` writes the tree's `draw` blob (panel, title boxes, scroll
//! hints, focus) and the content part's (row and cell boxes, guides, check boxes, icons, cell
//! buttons, cursor, fold arrows).

use luna_ecs::{Entity, Registry, Symbol};
use luna_platform_module::{
    INPUT_CAUSE_AGENT, INPUT_KEY, INPUT_MOUSE_BUTTON, INPUT_PAN, INPUT_POINTER_MOVED,
    INPUT_PRESSED, INPUT_WHEEL, InputEvent, MOD_ALT, MOD_CTRL, MOD_META, MOD_SHIFT,
};

use super::item_list::{SEARCH_BLOB, button_index, command_held, modifiers, now};
use super::tree::*;
use crate::draw::{DRAW_BLOB, DrawList, UiTexture};
use crate::layout::arrangers::split::texture_size;
use crate::style::{DATA_COLOR, DATA_CONSTANT, DATA_ICON, DATA_STYLEBOX, StyleBox, value};
use crate::text::{TEXT_BLOB, UiLabel};
use crate::widgets::range::{self, UiRange, UiScrollBar};
use crate::*;

/// Part names of a tree: its scroll bars, the clipping control holding the cell labels, a
/// cell label and a column title label.
pub const TREE_V_SCROLL_PART: &str = "v_scroll";
pub const TREE_H_SCROLL_PART: &str = "h_scroll";
pub const TREE_CONTENT_PART: &str = "content";
pub const TREE_CELL_PART: &str = "cell";
pub const TREE_TITLE_PART: &str = "title";

/// Seconds between typed characters that keep extending the type-ahead search.
const SEARCH_INTERVAL: f64 = 2.0;
/// Two left presses this close in seconds and units make a double click.
const DOUBLE_CLICK_TIME: f64 = 0.4;
const DOUBLE_CLICK_DISTANCE: f32 = 5.0;
/// Rows a page key moves.
const PAGE_ROWS: usize = 10;
/// Seconds a numeric range's spinner is held before it repeats, and between repeats.
const RANGE_REPEAT_DELAY: f64 = 0.6;
const RANGE_REPEAT: f64 = 0.05;

// ---- theme metrics ----

/// The theme values a tree's geometry reads.
#[derive(Clone, Debug, Default)]
pub(crate) struct Metrics {
    pub hsep: f32,
    pub vsep: f32,
    pub item_margin: f32,
    /// Inner item margins: left, top, right, bottom.
    pub inner: [f32; 4],
    pub check_hsep: f32,
    pub icon_hsep: f32,
    pub button_margin: f32,
    pub icon_max_width: i32,
    pub bar_hsep: f32,
    pub bar_vsep: f32,
    /// `scrollbar_margin_*`: left, top, right, bottom (-1 follows the panel).
    pub bar_margins: [f32; 4],
    pub guides: bool,
    /// The font's height, and in whole units as rows use it.
    pub text_h: f32,
    pub font_h: f32,
    /// The `panel` box's margins: left, top, right, bottom.
    pub panel: [f32; 4],
    pub checked: [f32; 2],
    pub updown: [f32; 2],
    pub select_arrow: [f32; 2],
    pub button_min: [f32; 2],
    pub button_offset: [f32; 2],
    pub title_min: [f32; 2],
    pub title_offset: [f32; 2],
}

fn int(registry: &Registry, e: Entity, name: &str) -> f32 {
    value(registry, e, DATA_CONSTANT, name).int() as f32
}

fn style_box(registry: &Registry, e: Entity, name: &str) -> Option<Entity> {
    value(registry, e, DATA_STYLEBOX, name).entity()
}

fn sb(registry: &Registry, e: Entity, name: &str) -> Option<StyleBox> {
    style_box(registry, e, name).and_then(|b| StyleBox::get(registry, b))
}

fn icon(registry: &Registry, e: Entity, name: &str) -> Option<Entity> {
    value(registry, e, DATA_ICON, name).entity()
}

fn icon_size(registry: &Registry, e: Entity, name: &str) -> [f32; 2] {
    texture_size(registry, icon(registry, e, name)).map(|v| v as f32)
}

impl Metrics {
    pub fn of(registry: &Registry, t: Entity) -> Metrics {
        let text_h = text::string_size(registry, t, "").map_or(0.0, |s| s[1]);
        let panel = sb(registry, t, "panel");
        let bp = sb(registry, t, "button_pressed");
        let title = sb(registry, t, "title_button_normal");
        Metrics {
            hsep: int(registry, t, "h_separation"),
            vsep: int(registry, t, "v_separation"),
            item_margin: int(registry, t, "item_margin"),
            inner: [
                int(registry, t, "inner_item_margin_left"),
                int(registry, t, "inner_item_margin_top"),
                int(registry, t, "inner_item_margin_right"),
                int(registry, t, "inner_item_margin_bottom"),
            ],
            check_hsep: int(registry, t, "check_h_separation"),
            icon_hsep: int(registry, t, "icon_h_separation"),
            button_margin: int(registry, t, "button_margin"),
            icon_max_width: int(registry, t, "icon_max_width") as i32,
            bar_hsep: int(registry, t, "scrollbar_h_separation"),
            bar_vsep: int(registry, t, "scrollbar_v_separation"),
            bar_margins: [
                int(registry, t, "scrollbar_margin_left"),
                int(registry, t, "scrollbar_margin_top"),
                int(registry, t, "scrollbar_margin_right"),
                int(registry, t, "scrollbar_margin_bottom"),
            ],
            guides: int(registry, t, "draw_guides") != 0.0,
            text_h,
            font_h: text_h.trunc(),
            panel: std::array::from_fn(|s| panel.map_or(0.0, |b| b.margin(s))),
            checked: icon_size(registry, t, "checked"),
            updown: icon_size(registry, t, "updown"),
            select_arrow: icon_size(registry, t, "select_arrow"),
            button_min: bp.map_or([0.0; 2], |b| b.min_size()),
            button_offset: bp.map_or([0.0; 2], |b| b.offset()),
            title_min: title.map_or([0.0; 2], |b| b.min_size()),
            title_offset: title.map_or([0.0; 2], |b| b.offset()),
        }
    }

    /// Godot's `_get_cell_icon_size`: the icon's region or texture size, scaled down to the
    /// smaller positive of the theme's and the cell's maximum width.
    fn cell_icon(&self, registry: &Registry, c: &UiTreeCell) -> [f32; 2] {
        let mut s = icon_of(registry, c);
        let mut max = self.icon_max_width.max(0);
        if c.icon_max_width > 0 && (max == 0 || c.icon_max_width < max) {
            max = c.icon_max_width;
        }
        if max > 0 && s[0] > max as f32 {
            s[1] = (s[1] * max as f32 / s[0]).trunc();
            s[0] = max as f32;
        }
        s
    }
}

/// The size of a cell's icon before scaling: its region, else its texture.
fn icon_of(registry: &Registry, c: &UiTreeCell) -> [f32; 2] {
    let r = c.icon_region;
    if r[2] != 0.0 || r[3] != 0.0 {
        return [r[2].abs(), r[3].abs()];
    }
    texture_size(registry, c.icon).map(|v| v as f32)
}

fn has_icon(registry: &Registry, c: &UiTreeCell) -> bool {
    c.icon
        .is_some_and(|t| registry.get::<UiTexture>(t).is_some())
}

fn button_texture(registry: &Registry, b: &UiTreeButton) -> [f32; 2] {
    texture_size(registry, b.texture).map(|v| v as f32)
}

// ---- rows ----

/// A shown row: its item, where it starts in content space (`x` its indentation), its height
/// with the separations, and its cells as stored and as shown.
#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub item: Entity,
    pub x: f32,
    pub y: f32,
    pub h: f32,
    pub cells: Vec<UiTreeCell>,
    pub texts: Vec<String>,
    pub shown: Vec<String>,
    pub buttons: Vec<Vec<UiTreeButton>>,
    /// Each cell's icon size (zero without one) and its buttons' texture sizes.
    pub icons: Vec<[f32; 2]>,
    pub button_sizes: Vec<Vec<[f32; 2]>>,
    pub min_w: Vec<f32>,
    /// It has children, and children it shows a fold arrow for.
    pub kids: bool,
    pub folds: bool,
    pub collapsed: bool,
    pub no_folding: bool,
}

/// What a tree shows, independent of its size.
pub(crate) struct Model {
    pub cfg: UiTree,
    pub m: Metrics,
    pub rows: Vec<Row>,
    pub cols: Vec<UiTreeColumn>,
    pub titles: Vec<String>,
    pub col_min: Vec<i32>,
    pub content: [f32; 2],
    pub title_h: f32,
    pub root: Option<Entity>,
}

impl Model {
    pub fn of(registry: &Registry, t: Entity) -> Option<Model> {
        let cfg = tree_config(registry, t).ok()?;
        let m = Metrics::of(registry, t);
        let n = columns(registry, t);
        let cols = tree_columns(registry, t);
        let titles = column_titles(registry, t);
        let root = tree_root(registry, t);
        let mut model = Model {
            cfg,
            m,
            rows: vec![],
            cols,
            titles,
            col_min: vec![0; n],
            content: [0.0; 2],
            title_h: 0.0,
            root,
        };
        if cfg.column_titles_visible {
            model.title_h = model.m.text_h + model.m.title_min[1];
        }
        if let Some(r) = root
            && row(registry, r).visible
        {
            let h = model.walk(registry, t, r, [0.0, 0.0]);
            let extra = if cfg.hide_root { model.m.vsep } else { 0.0 };
            model.content[1] = h + extra;
        }
        for c in 0..n {
            let col = model.cols[c];
            let mut w = col.custom_min_width as f32;
            if cfg.column_titles_visible {
                let tw = text::string_size(registry, t, &model.titles[c]).map_or(0.0, |s| s[0]);
                w = w.max(tw + model.m.title_min[0]);
            }
            if !col.clip_content {
                for r in &model.rows {
                    let indent = if c == 0 {
                        r.x + model.m.item_margin
                    } else {
                        model.m.hsep
                    };
                    w = w.max(r.min_w[c] + indent);
                }
            }
            model.col_min[c] = w as i32;
        }
        model.content[0] = model.col_min.iter().sum::<i32>() as f32;
        Some(model)
    }

    /// Adds the shown rows of `e`'s subtree from `pos`; returns its height.
    fn walk(&mut self, registry: &Registry, t: Entity, e: Entity, pos: [f32; 2]) -> f32 {
        let r = row(registry, e);
        if !r.visible {
            return 0.0;
        }
        let skip = Some(e) == self.root && self.cfg.hide_root;
        let kids = item_children(registry, e);
        let mut h = 0.0;
        if !skip {
            let n = self.col_min.len();
            let cells = item_cells(registry, e);
            let texts = item_texts(registry, e);
            let shown: Vec<String> = (0..n).map(|i| shown_text(&cells[i], &texts[i])).collect();
            let all = all_buttons(registry, e);
            let buttons: Vec<Vec<UiTreeButton>> = (0..n)
                .map(|i| {
                    all.iter()
                        .copied()
                        .filter(|b| b.column == i as i32)
                        .collect()
                })
                .collect();
            let icons = (0..n)
                .map(|i| {
                    if has_icon(registry, &cells[i]) {
                        self.m.cell_icon(registry, &cells[i])
                    } else {
                        [0.0; 2]
                    }
                })
                .collect();
            let button_sizes = (buttons.iter())
                .map(|bs| bs.iter().map(|b| button_texture(registry, b)).collect())
                .collect();
            let mut min_w = vec![0.0; n];
            let mut height = 0.0f32;
            for i in 0..n {
                let s = self.cell_min(registry, t, &cells[i], &texts[i], &shown[i], &buttons[i]);
                min_w[i] = s[0];
                height = height.max(s[1]);
            }
            height = height.max(self.m.font_h.max(r.custom_min_height as f32)) + self.m.vsep;
            h = height + self.m.vsep;
            let no_folding = r.disable_folding || self.cfg.hide_folding;
            let folds = !no_folding && kids.iter().any(|&k| row(registry, k).visible);
            self.rows.push(Row {
                item: e,
                x: pos[0],
                y: pos[1],
                h,
                cells,
                texts,
                shown,
                buttons,
                icons,
                button_sizes,
                min_w,
                kids: !kids.is_empty(),
                folds,
                collapsed: r.collapsed,
                no_folding,
            });
        }
        let mut at = if skip {
            pos
        } else {
            [pos[0] + self.m.item_margin, pos[1] + h]
        };
        let mut total = h;
        if !r.collapsed {
            for k in kids {
                let kh = self.walk(registry, t, k, at);
                at[1] += kh;
                total += kh;
            }
        }
        total
    }

    /// Godot's `TreeItem::get_minimum_size` of one cell.
    fn cell_min(
        &self,
        registry: &Registry,
        t: Entity,
        c: &UiTreeCell,
        raw: &str,
        shown: &str,
        buttons: &[UiTreeButton],
    ) -> [f32; 2] {
        let m = &self.m;
        let mut w = m.inner[0] + m.inner[2];
        let base = m.inner[1] + m.inner[3];
        let mut ch = base;
        if !raw.is_empty() {
            if c.overrun == text::OVERRUN_NO_TRIMMING {
                w += text::string_size(registry, t, shown).map_or(0.0, |s| s[0]);
            }
            ch = ch.max(m.text_h);
        }
        if c.mode == CELL_MODE_CHECK {
            w += m.checked[0] + m.hsep;
            ch = ch.max(m.checked[1]);
        } else if c.mode == CELL_MODE_RANGE {
            let s = if raw.is_empty() {
                m.updown
            } else {
                m.select_arrow
            };
            w += s[0] + m.hsep;
            ch = ch.max(s[1]);
        }
        if has_icon(registry, c) {
            let s = m.cell_icon(registry, c);
            w += s[0] + m.icon_hsep;
            ch = ch.max(s[1]);
        }
        for b in buttons {
            if b.texture.is_some() {
                let s = button_texture(registry, b);
                w += s[0] + m.button_min[0] + m.button_margin;
                ch = ch.max(s[1]);
            }
        }
        [w, (base + ch).trunc()]
    }

    pub fn row_of(&self, e: Entity) -> Option<&Row> {
        self.rows.iter().find(|r| r.item == e)
    }
}

// ---- view ----

/// Where a tree of a given size shows its model: the content rect (inside the panel, less the
/// shown bars), the scroll offset, the column widths.
#[derive(Clone, Debug, Default)]
pub(crate) struct View {
    pub size: [f32; 2],
    pub rtl: bool,
    /// The panel's content rect (x, y, width, height) less the shown bars.
    pub content: [f32; 4],
    pub offset: [f32; 2],
    pub widths: Vec<i32>,
}

impl View {
    pub fn draw_ofs(&self, model: &Model) -> [f32; 2] {
        [self.content[0], self.content[1] + model.title_h]
    }

    pub fn draw_size(&self, model: &Model) -> [f32; 2] {
        [self.content[2], self.content[3] - model.title_h]
    }

    /// The clip rect of the rows (Godot's `main_clip_rect`): below the titles when they show,
    /// to the panel's bottom margin.
    pub fn clip(&self, model: &Model) -> [f32; 4] {
        let ofs = self.draw_ofs(model);
        let top = if model.cfg.column_titles_visible {
            ofs[1]
        } else {
            0.0
        };
        let bottom = ofs[1] + self.draw_size(model)[1] + model.m.panel[3];
        [0.0, top, self.size[0], bottom - top]
    }

    pub fn mirror(&self, r: [f32; 4]) -> [f32; 4] {
        if self.rtl {
            [self.size[0] - r[0] - r[2], r[1], r[2], r[3]]
        } else {
            r
        }
    }

    /// Godot's `get_column_width`.
    pub fn width(&self, c: usize) -> f32 {
        self.widths.get(c).copied().unwrap_or(0) as f32
    }
}

/// The scrollbar layout rect (Godot's `_get_scrollbar_layout_rect`).
fn bar_rect(m: &Metrics, size: [f32; 2], panel: [f32; 4]) -> [f32; 4] {
    let [bl, bt, br, bb] = m.bar_margins;
    let top = if bt < 0.0 { panel[1] } else { bt };
    let right = if br < 0.0 {
        panel[0] + panel[2]
    } else {
        size[0] - br
    };
    let bottom = if bb < 0.0 {
        panel[1] + panel[3]
    } else {
        size[1] - bb
    };
    let left = if bl < 0.0 { panel[0] } else { bl };
    [left, top, right - left, bottom - top]
}

fn size_of(registry: &Registry, e: Entity) -> [f32; 2] {
    registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size)
}

fn shown(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiCanvas>(e).is_some_and(|c| c.visible)
}

fn bar_value(registry: &Registry, bar: Entity) -> f64 {
    registry.get::<UiRange>(bar).map_or(0.0, |r| r.value)
}

fn bound_min(registry: &Registry, bar: Entity) -> [f32; 2] {
    layout::arrangers::kid(registry, bar).bound_min()
}

fn is_rtl(registry: &Registry, e: Entity) -> bool {
    registry
        .get::<UiGlobal>(e)
        .is_some_and(|g| g.flags & GLOBAL_RTL != 0)
}

impl View {
    /// The view of tree `t` as its bars are now.
    pub fn of(registry: &Registry, t: Entity, model: &Model, bars: [Entity; 2]) -> View {
        let size = size_of(registry, t);
        let [pl, pt, pr, pb] = model.m.panel;
        let panel_rect = [pl, pt, size[0] - pl - pr, size[1] - pt - pb];
        let [v, h] = bars;
        let vis = [shown(registry, v), shown(registry, h)];
        let bar_min = [bound_min(registry, v), bound_min(registry, h)];
        let br = bar_rect(&model.m, size, panel_rect);
        let v_size = if vis[0] {
            bar_min[0][0] + model.m.bar_hsep
        } else {
            0.0
        };
        let h_size = if vis[1] {
            bar_min[1][1] + model.m.bar_vsep
        } else {
            0.0
        };
        let begin = [br[0] + br[2] - v_size, br[1] + br[3] - h_size];
        let off = [
            (panel_rect[0] + panel_rect[2] - begin[0]).max(0.0),
            (panel_rect[1] + panel_rect[3] - begin[1]).max(0.0),
        ];
        let content = [
            panel_rect[0],
            panel_rect[1],
            panel_rect[2] - off[0],
            panel_rect[3] - off[1],
        ];
        let offset = [
            if vis[1] { bar_value(registry, h) } else { 0.0 } as f32,
            if vis[0] { bar_value(registry, v) } else { 0.0 } as f32,
        ];
        let mut expand_area = content[2] as i32;
        let mut ratios = 0;
        for (c, col) in model.cols.iter().enumerate() {
            expand_area -= model.col_min[c];
            if col.expand {
                ratios += col.expand_ratio;
            }
        }
        let widths = model
            .cols
            .iter()
            .enumerate()
            .map(|(c, col)| {
                let mut w = model.col_min[c];
                if col.expand && expand_area >= ratios && ratios > 0 {
                    w += expand_area * col.expand_ratio / ratios;
                }
                w
            })
            .collect();
        View {
            size,
            rtl: is_rtl(registry, t),
            content,
            offset: [offset[0].trunc(), offset[1].trunc()],
            widths,
        }
    }
}

// ---- cells on screen ----

/// One cell of a row as drawn (Godot's `draw_item` walk): its column, its content rect and
/// cell rect in tree space before mirroring, where it starts and the width it has with its
/// buttons.
#[derive(Clone, Debug)]
pub(crate) struct CellBox {
    pub col: usize,
    pub item_rect: [f32; 4],
    pub cell_rect: [f32; 4],
    /// The content-space x where the cell starts.
    pub ofs: f32,
    pub with_buttons: f32,
}

fn button_w(m: &Metrics, size: [f32; 2]) -> f32 {
    size[0] + m.button_min[0]
}

/// The cells of row `r` drawn at tree-space y `y`.
pub(crate) fn cell_boxes(model: &Model, view: &View, r: &Row, y: f32) -> Vec<CellBox> {
    let m = &model.m;
    let draw_ofs = view.draw_ofs(model);
    let draw_w = view.draw_size(model)[0];
    let n = model.cols.len();
    let mut out = vec![];
    let mut ofs = r.x + if r.no_folding { m.hsep } else { m.item_margin };
    let mut skip = 0;
    for i in 0..n {
        if skip > 0 {
            skip -= 1;
            continue;
        }
        let mut item_width = view.width(i);
        if i == 0 {
            item_width -= ofs;
            if item_width <= 0.0 {
                ofs = view.width(0);
                continue;
            }
        } else {
            ofs += m.hsep;
            item_width -= m.hsep;
        }
        if r.cells[i].expand_right {
            let mut plus = 1;
            while i + plus < n
                && !r.cells[i + plus].editable
                && r.cells[i + plus].mode == CELL_MODE_STRING
                && r.shown[i + plus].is_empty()
                && r.cells[i + plus].icon.is_none()
            {
                item_width += view.width(i + plus);
                plus += 1;
                skip += 1;
            }
        }
        let buttons: f32 = (r.button_sizes[i].iter())
            .map(|&s| button_w(m, s) + m.button_margin)
            .sum();
        if !r.buttons[i].is_empty() {
            let total_ofs = ofs - view.offset[0];
            if total_ofs + item_width > draw_w {
                item_width = buttons.max(draw_w - total_ofs);
            }
        }
        let with_buttons = item_width;
        item_width -= buttons;
        let item_rect = [ofs - view.offset[0] + draw_ofs[0], y, item_width, r.h];
        let mut cell_rect = item_rect;
        if i != 0 {
            cell_rect[0] -= m.hsep;
            cell_rect[2] += m.hsep;
        }
        out.push(CellBox {
            col: i,
            item_rect,
            cell_rect,
            ofs,
            with_buttons,
        });
        if i == 0 {
            ofs = view.width(0);
        } else {
            ofs += item_width + buttons;
        }
    }
    out
}

/// The rect in tree `t`'s space (mirrored under RTL) an editor of cell `col` of item `e`
/// covers: Godot's focus rect, the cell after its indentation, less its icon unless `whole`.
pub(crate) fn cell_editor_rect(
    registry: &Registry,
    t: Entity,
    e: Entity,
    col: usize,
    whole: bool,
) -> Option<[f32; 4]> {
    let (model, view, _) = snapshot(registry, t)?;
    let r = model.row_of(e)?;
    let y = row_y(&model, &view, r);
    let cb = cell_boxes(&model, &view, r, y)
        .into_iter()
        .find(|b| b.col == col)?;
    let mut rect = cb.cell_rect;
    if !whole && has_icon(registry, &r.cells[col]) {
        let ofs = r.icons[col][0] + model.m.icon_hsep;
        rect[0] += ofs;
        rect[2] -= ofs;
    }
    Some(view.mirror(rect))
}

/// The tree-space y of row `r` in `view`.
pub(crate) fn row_y(model: &Model, view: &View, r: &Row) -> f32 {
    r.y - view.offset[1] + view.draw_ofs(model)[1]
}

/// Whether row `r` shows in the rows' clip rect.
fn on_screen(model: &Model, view: &View, r: &Row) -> bool {
    let y = row_y(model, view, r);
    let [_, top, _, h] = view.clip(model);
    y + r.h > top && y < top + h
}

/// The hover state of a tree as its drawing reads it.
struct Hover {
    item: Option<Entity>,
    column: i32,
    button: i32,
    header: bool,
}

impl Hover {
    /// The hover tree `t` shows: none while a drag may drop on it (Godot hides hover
    /// highlights while a drop mode is set).
    fn shown(registry: &Registry, model: &Model, s: &UiTreeState) -> Hover {
        if dropping(registry, model) {
            return Hover::of(&UiTreeState::default());
        }
        Hover::of(s)
    }

    fn of(s: &UiTreeState) -> Hover {
        Hover {
            item: s.hovered,
            column: s.hovered_column,
            button: s.hovered_button,
            header: s.hovered_title >= 0,
        }
    }

    fn row(&self, e: Entity) -> bool {
        !self.header && self.item == Some(e)
    }

    fn cell(&self, e: Entity, c: usize) -> bool {
        self.row(e) && self.column == c as i32
    }
}

/// What a cell shows besides its boxes: its text (a label rect, alignment and colour), its
/// icon's rect, its check box or range arrow (texture and position), a custom cell's content
/// rect (where its drawing goes) and button box, all in tree space.
#[derive(Clone, Debug, Default)]
pub(crate) struct Content {
    pub label: Option<([f32; 4], u8, [f32; 4])>,
    pub icon: Option<[f32; 4]>,
    pub mark: Option<(Entity, [f32; 2])>,
    pub custom: Option<[f32; 4]>,
    pub button: Option<(&'static str, [f32; 4])>,
}

/// Whether the pointer's left button is held.
fn left_held(registry: &Registry) -> bool {
    registry
        .find_singleton(luna_platform_module::PLATFORM)
        .and_then(|p| registry.get::<luna_platform_module::PointerState>(p))
        .is_some_and(|p| p.buttons & 1 != 0)
}

fn color(registry: &Registry, t: Entity, name: &str) -> [f32; 4] {
    value(registry, t, DATA_COLOR, name).color()
}

/// The text colour of cell `c` of row `r` (Godot's `cell_color`).
fn cell_color(
    registry: &Registry,
    t: Entity,
    model: &Model,
    r: &Row,
    c: usize,
    hover: &Hover,
) -> [f32; 4] {
    let cell = &r.cells[c];
    if cell.mode == CELL_MODE_CHECK && !cell.editable {
        return color(registry, t, "font_disabled_color");
    }
    if cell.custom_color {
        return cell.color;
    }
    let as_hover = if model.cfg.select_mode == TREE_SELECT_ROW {
        hover.row(r.item)
    } else {
        hover.cell(r.item, c)
    };
    let dim = as_hover && hover.cell(r.item, c) && hover.button != -1;
    let name = match (cell.selected, as_hover, dim) {
        (true, true, _) => "font_hovered_selected_color",
        (true, false, _) => "font_selected_color",
        (false, _, true) => "font_hovered_dimmed_color",
        (false, true, false) => "font_hovered_color",
        _ => "font_color",
    };
    color(registry, t, name)
}

/// What cell `cb` of row `r` shows, in tree space (mirrored under RTL).
fn content(
    registry: &Registry,
    t: Entity,
    model: &Model,
    view: &View,
    r: &Row,
    cb: &CellBox,
    hover: &Hover,
) -> Content {
    let m = &model.m;
    let c = cb.col;
    let cell = &r.cells[c];
    let [x, y, w, h] = cb.item_rect;
    let mut rect = [
        x + m.inner[0],
        y + m.inner[1],
        w - m.inner[0] - m.inner[2],
        h - m.inner[1] - m.inner[3],
    ];
    let text_y = rect[1] + ((rect[3] - m.text_h) * 0.5).floor();
    let mut col = cell_color(registry, t, model, r, c, hover);
    let mut out = Content::default();
    // Godot's custom cell: the game's drawing over the cell; editable, an arrow at its end and
    // as a button a box before it, the text inside.
    if cell.mode == CELL_MODE_CUSTOM {
        out.custom = Some(view.mirror(rect));
        if cell.editable {
            let s = m.select_arrow;
            if let Some(i) = icon(registry, t, "select_arrow") {
                let at = [
                    rect[0] + rect[2] - s[0],
                    rect[1] + ((rect[3] - s[1]) / 2.0).floor(),
                ];
                let at = view.mirror([at[0], at[1], s[0], s[1]]);
                out.mark = Some((i, [at[0], at[1]]));
            }
            rect[2] -= s[0];
            if cell.custom_button {
                let name = match (hover.cell(r.item, c), left_held(registry)) {
                    (true, true) => "custom_button_pressed",
                    (true, false) => "custom_button_hover",
                    _ => "custom_button",
                };
                if name == "custom_button_hover" {
                    col = color(registry, t, "custom_button_font_highlight");
                }
                out.button = Some((name, view.mirror(rect)));
                if let Some(b) = sb(registry, t, "custom_button") {
                    let (min, o) = (b.min_size(), b.offset());
                    rect = [
                        rect[0] + o[0],
                        rect[1] + o[1],
                        rect[2] - min[0],
                        rect[3] - min[1],
                    ];
                }
            }
        }
    }
    let label = |x: f32, w: f32, align: u8| {
        let r = view.mirror([x, text_y, w.max(0.0), m.text_h]);
        Some((r, align, col))
    };
    match cell.mode {
        CELL_MODE_ICON => {
            if has_icon(registry, cell) {
                let s = r.icons[c];
                let at = [
                    rect[0] + ((rect[2] - s[0]) / 2.0).trunc(),
                    rect[1] + ((rect[3] - s[1]) / 2.0).trunc(),
                ];
                out.icon = Some(view.mirror([at[0], at[1], s[0], s[1]]));
            }
        }
        CELL_MODE_RANGE => {
            let raw = &r.texts[c];
            if !raw.is_empty() && !cell.editable {
                return out;
            }
            let (name, s) = if raw.is_empty() {
                ("updown", m.updown)
            } else {
                ("select_arrow", m.select_arrow)
            };
            if !r.shown[c].is_empty() {
                out.label = label(rect[0], rect[2] - s[0], text::ALIGN_LEFT);
            }
            if cell.editable
                && let Some(i) = icon(registry, t, name)
            {
                let at = [
                    rect[0] + rect[2] - s[0],
                    rect[1] + ((rect[3] - s[1]) / 2.0).floor(),
                ];
                let at = view.mirror([at[0], at[1], s[0], s[1]]);
                out.mark = Some((i, [at[0], at[1]]));
            }
        }
        mode => {
            if mode == CELL_MODE_CHECK {
                let name = match (cell.editable, cell.indeterminate, cell.checked) {
                    (true, true, _) => "indeterminate",
                    (true, false, true) => "checked",
                    (true, false, false) => "unchecked",
                    (false, true, _) => "indeterminate_disabled",
                    (false, false, true) => "checked_disabled",
                    (false, false, false) => "unchecked_disabled",
                };
                if let Some(i) = icon(registry, t, name) {
                    let s = texture_size(registry, Some(i)).map(|v| v as f32);
                    let at = [rect[0], rect[1] + ((rect[3] - m.checked[1]) / 2.0).floor()];
                    let at = view.mirror([at[0], at[1], s[0], s[1]]);
                    out.mark = Some((i, [at[0], at[1]]));
                }
                let check_w = m.checked[0] + m.check_hsep;
                rect[0] += check_w;
                rect[2] -= check_w;
            }
            // Godot's `draw_item_rect`: the icon goes before the text, both placed by the
            // cell's alignment.
            let shown = &r.shown[c];
            let icon_w = if has_icon(registry, cell) {
                (r.icons[c][0] + m.icon_hsep).min(rect[2])
            } else {
                0.0
            };
            let align = cell.text_alignment;
            let mut start = rect[0];
            if icon_w > 0.0 && align != text::ALIGN_LEFT && align != text::ALIGN_FILL {
                let tw = text::string_size(registry, t, shown).map_or(0.0, |s| s[0]);
                let tw = tw.min(rect[2] - icon_w);
                let empty = rect[2] - icon_w - tw;
                start += if align == text::ALIGN_H_CENTER {
                    (empty / 2.0).trunc()
                } else {
                    empty
                };
            }
            if icon_w > 0.0 {
                let mut s = r.icons[c];
                if s[0] > rect[2] {
                    s[0] = rect[2];
                }
                let at = [start, rect[1] + ((rect[3] - s[1]) / 2.0).floor()];
                out.icon = Some(view.mirror([at[0], at[1], s[0], s[1]]));
            }
            if !shown.is_empty() {
                let lx = start + icon_w;
                let align = if icon_w > 0.0 {
                    text::ALIGN_LEFT
                } else {
                    align
                };
                out.label = label(lx, rect[0] + rect[2] - lx, align);
            }
        }
    }
    out
}

// ---- parts ----

fn part_named(registry: &Registry, e: Entity, owner: Entity, name: &str) -> Vec<Entity> {
    let Some(sym) = registry.symbol(name).map(|s| s.0) else {
        return vec![];
    };
    let kids = tree::children(registry, e);
    kids.into_iter()
        .filter(|&k| {
            registry
                .get::<UiPart>(k)
                .is_some_and(|p| p.owner == Some(owner) && p.part == sym)
        })
        .collect()
}

/// The vertical and horizontal scroll bars and the content part of tree `t`.
pub(crate) fn find_parts(registry: &Registry, t: Entity) -> Option<[Entity; 3]> {
    let one = |name| part_named(registry, t, t, name).first().copied();
    Some([
        one(TREE_V_SCROLL_PART)?,
        one(TREE_H_SCROLL_PART)?,
        one(TREE_CONTENT_PART)?,
    ])
}

fn spawn_part(
    registry: &mut Registry,
    parent: Entity,
    owner: Entity,
    kind: &str,
    name: &str,
) -> Entity {
    let sym = registry.intern(name).0;
    let p = spawn(registry, kind, Some(parent)).expect("a tree is a node");
    registry.get_mut::<UiNode>(p).unwrap().flags |= NODE_PART;
    registry.get_mut::<UiFocus>(p).unwrap().mode = FOCUS_NONE;
    registry.insert(
        p,
        (UiPart {
            owner: Some(owner),
            part: sym,
        },),
    );
    p
}

fn ensure_parts(registry: &mut Registry, t: Entity) -> [Entity; 3] {
    if let Some(p) = find_parts(registry, t) {
        return p;
    }
    let content = part_named(registry, t, t, TREE_CONTENT_PART)
        .first()
        .copied()
        .unwrap_or_else(|| {
            let p = spawn_part(registry, t, t, "control", TREE_CONTENT_PART);
            registry.get_mut::<UiCanvas>(p).unwrap().clip_contents = true;
            registry.get_mut::<UiMouse>(p).unwrap().filter = MOUSE_IGNORE;
            p
        });
    let mut bars = [t; 2];
    for (i, (name, kind)) in [
        (TREE_V_SCROLL_PART, "vscroll_bar"),
        (TREE_H_SCROLL_PART, "hscroll_bar"),
    ]
    .into_iter()
    .enumerate()
    {
        bars[i] = part_named(registry, t, t, name)
            .first()
            .copied()
            .unwrap_or_else(|| {
                let p = spawn_part(registry, t, t, kind, name);
                registry.get_mut::<UiCanvas>(p).unwrap().visible = false;
                p
            });
    }
    [bars[0], bars[1], content]
}

/// The vertical and horizontal scroll bars of tree `t`, spawned when it has none yet.
pub fn tree_scroll_bars(registry: &mut Registry, t: Entity) -> Result<[Entity; 2], String> {
    tree_config(registry, t)?;
    let [v, h, _] = ensure_parts(registry, t);
    Ok([v, h])
}

/// The content part of tree `t`: the clipping control holding its cell labels.
pub fn tree_content_part(registry: &mut Registry, t: Entity) -> Result<Entity, String> {
    tree_config(registry, t)?;
    Ok(ensure_parts(registry, t)[2])
}

/// The scroll position of tree `t`: the values of its shown bars (Godot's `get_scroll`).
pub fn tree_scroll(registry: &Registry, t: Entity) -> [f32; 2] {
    let Some([v, h, _]) = find_parts(registry, t) else {
        return [0.0; 2];
    };
    let val = |b| {
        if shown(registry, b) {
            bar_value(registry, b)
        } else {
            0.0
        }
    };
    [val(h) as f32, val(v) as f32]
}

/// The label parts named `name` under `parent`, as many as `n`: missing ones are spawned,
/// extra ones hidden.
fn labels(
    registry: &mut Registry,
    parent: Entity,
    owner: Entity,
    name: &str,
    n: usize,
) -> Vec<Entity> {
    let mut have = part_named(registry, parent, owner, name);
    while have.len() < n {
        let p = spawn_part(registry, parent, owner, "label", name);
        registry.get_mut::<UiMouse>(p).unwrap().filter = MOUSE_IGNORE;
        registry.insert(p, (UiTreeText::default(),));
        have.push(p);
    }
    for &extra in &have[n..] {
        let c = *registry.get::<UiCanvas>(extra).unwrap();
        put(
            registry,
            extra,
            UiCanvas {
                visible: false,
                ..c
            },
        );
    }
    have.truncate(n);
    have
}

/// One label to show: its text, rect in its parent's space, alignment, colour and settings.
struct Shown {
    text: String,
    rect: [f32; 4],
    align: u8,
    color: [f32; 4],
    overrun: u8,
    direction: u8,
    translate: bool,
}

/// Places label `e` as `s` says; returns whether anything a layout reads changed.
fn show_label(registry: &mut Registry, e: Entity, s: &Shown) -> bool {
    let mut changed = false;
    let id = registry.register_blob(TEXT_BLOB);
    if registry.blob(e, id) != Some(s.text.as_bytes()) {
        text::set_text(registry, e, &s.text);
        changed = true;
    }
    let l = registry.get::<UiLabel>(e).copied().unwrap_or_default();
    let label = UiLabel {
        h_align: s.align,
        v_align: text::VALIGN_TOP,
        autowrap: text::AUTOWRAP_OFF,
        overrun: s.overrun,
        text_direction: s.direction,
        auto_translate: s.translate,
        ..l
    };
    changed |= put(registry, e, label);
    changed |= place(registry, e, s.rect);
    let c = *registry.get::<UiCanvas>(e).unwrap();
    changed |= put(registry, e, UiCanvas { visible: true, ..c });
    if put(registry, e, UiTreeText { color: s.color }) && !changed {
        // The text paints again in its new colour.
        registry.get_mut::<UiLabel>(e);
    }
    changed
}

fn place(registry: &mut Registry, e: Entity, rect: [f32; 4]) -> bool {
    let [x, y, w, h] = rect;
    let p = *registry.get::<UiPlace>(e).unwrap();
    put(
        registry,
        e,
        UiPlace {
            anchors: [0.0; 4],
            offsets: [x, y, x + w, y + h],
            ..p
        },
    )
}

// ---- layout ----

/// The measure function of trees.
pub(crate) fn measure_fn(registry: &Registry, e: Entity) -> Option<layout::MeasureFn> {
    registry.get::<UiTree>(e)?;
    Some(layout::MeasureFn {
        min: tree_min,
        height_for_width: false,
    })
}

/// Godot's `get_minimum_size`: the panel, the titles, and per axis the bar when it scrolls,
/// else the content.
fn tree_min(registry: &Registry, e: Entity, _width: f32) -> [f32; 2] {
    let Some(c) = registry.get::<UiTree>(e).copied() else {
        return [0.0; 2];
    };
    let panel = sb(registry, e, "panel").map_or([0.0; 2], |b| b.min_size());
    let bars = find_parts(registry, e);
    let bar = |i: usize| bars.map_or([0.0; 2], |b| bound_min(registry, b[i]));
    let mut min = [panel[0], panel[1] + c.title_height];
    let mut content = c.content;
    if c.scroll_horizontal_enabled {
        content[0] = 0.0;
        min[1] += bar(1)[1];
    }
    if c.scroll_vertical_enabled {
        min[0] += bar(0)[0];
        content[1] = 0.0;
    }
    [min[0] + content[0], min[1] + content[1]]
}

/// Godot's `update_scrollbars`: shows the bars the content needs, sets their ranges and
/// places them. Returns whether anything a layout reads changed.
fn update_bars(registry: &mut Registry, t: Entity, model: &Model, bars: [Entity; 2]) -> bool {
    let size = size_of(registry, t);
    let [pl, pt, pr, pb] = model.m.panel;
    let panel = [pl, pt, size[0] - pl - pr, size[1] - pt - pb];
    let [v, h] = bars;
    let (vmin, hmin) = (bound_min(registry, v), bound_min(registry, h));
    let content = model.content;
    let mut tcs = [panel[2], panel[3] - model.title_h];
    let mut dv = content[1] > tcs[1];
    let mut dh = content[0] > tcs[0];
    for _ in 0..2 {
        if dh {
            tcs[1] = panel[3] - model.title_h - hmin[1];
            dv = content[1] > tcs[1];
        }
        if dv {
            tcs[0] = panel[2] - vmin[0];
            dh = content[0] > tcs[0];
        }
    }
    let mut changed = false;
    for (bar, need, max, page) in [(v, dv, content[1], tcs[1]), (h, dh, content[0], tcs[0])] {
        let r = registry.get::<UiRange>(bar).copied().unwrap_or_default();
        if need {
            put(
                registry,
                bar,
                UiRange {
                    min: 0.0,
                    max: max as f64,
                    page: page as f64,
                    ..r
                },
            );
        }
        let value = if need { r.value } else { 0.0 };
        let _ = range::set(registry, bar, value, Some(events::CAUSE_API));
        let c = *registry.get::<UiCanvas>(bar).unwrap();
        changed |= put(registry, bar, UiCanvas { visible: need, ..c });
    }
    if let Some(&sbar) = registry.get::<UiScrollBar>(v) {
        put(
            registry,
            v,
            UiScrollBar {
                custom_step: model.m.font_h as f64,
                ..sbar
            },
        );
    }
    let br = bar_rect(&model.m, size, panel);
    let v_rect = [
        br[0] + br[2] - vmin[0],
        br[1],
        vmin[0],
        br[3] - if dh { hmin[1] } else { 0.0 },
    ];
    let h_rect = [
        br[0],
        br[1] + br[3] - hmin[1],
        br[2] - if dv { vmin[0] } else { 0.0 },
        hmin[1],
    ];
    changed |= place(registry, v, v_rect);
    changed |= place(registry, h, h_rect);
    changed
}

/// Godot's `ensure_cursor_is_visible` and `scroll_to_item`: the least scroll (or the centring
/// one) that shows the row (and the cursor's column).
fn apply_scroll(registry: &mut Registry, t: Entity, model: &Model, view: &View, bars: [Entity; 2]) {
    let mut s = state(registry, t);
    let screen = [view.content[2], view.content[3] - model.title_h];
    let set = |registry: &mut Registry, bar: Entity, v: f32| {
        let _ = range::set(registry, bar, v as f64, Some(events::CAUSE_API));
    };
    let vertical = |registry: &mut Registry, r: &Row, center: bool| {
        let v = bar_value(registry, bars[0]) as f32;
        if center {
            set(registry, bars[0], r.y - ((screen[1] - r.h) / 2.0).max(0.0));
        } else if r.h > screen[1] {
            set(registry, bars[0], r.y);
        } else if r.y + r.h > v + screen[1] {
            set(registry, bars[0], r.y - screen[1] + r.h);
        } else if r.y < v {
            set(registry, bars[0], r.y);
        }
    };
    if s.ensure_visible {
        s.ensure_visible = false;
        if let Some(r) = s.cursor.and_then(|c| model.row_of(c))
            && s.cursor_column >= 0
        {
            vertical(registry, r, false);
            if model.cfg.select_mode != TREE_SELECT_ROW {
                let c = s.cursor_column as usize;
                let x: f32 = (0..c).map(|i| view.width(i)).sum();
                let w = view.width(c);
                let hv = bar_value(registry, bars[1]) as f32;
                if w > screen[0] || x < hv {
                    set(registry, bars[1], x);
                } else if x + w > hv + screen[0] {
                    set(registry, bars[1], x - screen[0] + w);
                }
            }
        }
    }
    if let Some(e) = s.scroll_to.take() {
        if let Some(r) = model.row_of(e) {
            vertical(registry, r, s.scroll_center);
        }
        s.scroll_center = false;
    }
    let now = state(registry, t);
    put(
        registry,
        t,
        UiTreeState {
            ensure_visible: s.ensure_visible,
            scroll_to: s.scroll_to,
            scroll_center: s.scroll_center,
            ..now
        },
    );
}

/// Shows and places the tree's labels: the column titles and one per shown cell text.
fn place_labels(
    registry: &mut Registry,
    t: Entity,
    model: &Model,
    view: &View,
    content_part: Entity,
) -> bool {
    let s = state(registry, t);
    let hover = Hover::shown(registry, model, &s);
    let clip = view.clip(model);
    let mut changed = place(registry, content_part, clip);
    let mut cells = vec![];
    for r in model.rows.iter().filter(|r| on_screen(model, view, r)) {
        let y = row_y(model, view, r);
        for cb in cell_boxes(model, view, r, y) {
            let c = content(registry, t, model, view, r, &cb, &hover);
            if let Some((rect, align, color)) = c.label {
                let cell = &r.cells[cb.col];
                cells.push(Shown {
                    text: r.shown[cb.col].clone(),
                    rect: [rect[0] - clip[0], rect[1] - clip[1], rect[2], rect[3]],
                    align,
                    color,
                    overrun: cell.overrun,
                    direction: cell.text_direction,
                    translate: !(cell.editable && cell.mode == CELL_MODE_STRING),
                });
            }
        }
    }
    let ls = labels(registry, content_part, t, TREE_CELL_PART, cells.len());
    for (e, s) in ls.into_iter().zip(&cells) {
        changed |= show_label(registry, e, s);
    }
    let mut titles = vec![];
    if model.cfg.column_titles_visible {
        let tc = color(registry, t, "title_button_color");
        let mut x = model.m.panel[0];
        for (c, col) in model.cols.iter().enumerate() {
            let w = view.width(c);
            let r = view.mirror([x - view.offset[0], model.m.panel[1], w, model.title_h]);
            x += w;
            let y = r[1] + ((model.title_h - model.m.text_h) / 2.0).trunc();
            titles.push(Shown {
                text: model.titles[c].clone(),
                rect: [
                    r[0] + model.m.title_offset[0],
                    y,
                    (w - model.m.title_min[0]).max(0.0),
                    model.m.text_h,
                ],
                align: col.title_alignment,
                color: tc,
                overrun: text::OVERRUN_TRIM_ELLIPSIS,
                direction: col.title_direction,
                translate: true,
            });
        }
    }
    let ls = labels(registry, t, t, TREE_TITLE_PART, titles.len());
    for (e, s) in ls.into_iter().zip(&titles) {
        changed |= show_label(registry, e, s);
    }
    changed
}

/// Keeps tree `t`'s parts, measures its rows and places its parts for its current size; with
/// `settle`, applies a pending scroll. Returns whether anything a layout reads changed.
fn refresh(registry: &mut Registry, t: Entity, settle: bool) -> bool {
    let [v, h, content_part] = ensure_parts(registry, t);
    forget(registry, t);
    let Some(model) = Model::of(registry, t) else {
        return false;
    };
    let c = tree_config(registry, t).unwrap();
    let mut changed = put(
        registry,
        t,
        UiTree {
            content: model.content,
            title_height: model.title_h,
            ..c
        },
    );
    changed |= update_bars(registry, t, &model, [v, h]);
    // A scroll since the last pass (not one the tree applies below) closes the editor.
    let moved = View::of(registry, t, &model, [v, h])
        .offset
        .map(|o| o as i32)
        != c.scroll;
    let hidden = registry
        .get::<UiGlobal>(t)
        .is_some_and(|g| g.flags & GLOBAL_VISIBLE_IN_TREE == 0);
    if moved || hidden {
        super::tree_edit::hide(registry, t);
    }
    if settle {
        let view = View::of(registry, t, &model, [v, h]);
        apply_scroll(registry, t, &model, &view, [v, h]);
    }
    let view = View::of(registry, t, &model, [v, h]);
    let c = tree_config(registry, t).unwrap();
    let scroll = view.offset.map(|o| o as i32);
    changed |= put(registry, t, UiTree { scroll, ..c });
    changed |= place_labels(registry, t, &model, &view, content_part);
    changed
}

/// Before layout: applies what tree editors reported, keeps every tree's parts and rows,
/// forgets the hover once the pointer left.
pub(crate) fn sync(registry: &mut Registry) {
    super::tree_edit::react(registry);
    // shortcut: every item of every tree is walked a few times a frame; follow the item change
    // logs when trees get long.
    for (t, _) in all::<UiTree>(registry) {
        if registry.get::<UiNode>(t).is_none() {
            continue;
        }
        let inside = registry
            .get::<UiState>(t)
            .is_some_and(|st| st.flags & STATE_HOVERED != 0);
        if !inside {
            let s = state(registry, t);
            put(
                registry,
                t,
                UiTreeState {
                    hovered: None,
                    hovered_column: -1,
                    hovered_button: -1,
                    hovered_title: -1,
                    ..s
                },
            );
        }
        let focus_seen = registry
            .get::<UiState>(t)
            .is_some_and(|st| st.flags & STATE_FOCUSED != 0);
        let s = state(registry, t);
        put(registry, t, UiTreeState { focus_seen, ..s });
        repeat_spinner(registry, t);
        drop_tick(registry, t);
        refresh(registry, t, false);
    }
}

/// After layout: sets the bars for the new size, applies a pending scroll and places the parts
/// again. Returns whether anything a layout reads changed.
pub(crate) fn after_layout(registry: &mut Registry) -> bool {
    let mut changed = false;
    for (t, _) in all::<UiTree>(registry) {
        if registry.get::<UiNode>(t).is_some() {
            changed |= refresh(registry, t, true);
            super::tree_edit::place(registry, t);
        }
    }
    changed
}

// ---- hit testing ----

/// Godot's `_find_column_and_button_at_pos`: the column at content-space `x` in row `r`
/// indented by `x_ofs`, the button under it (-1 none), and off a button `x` in the column's
/// content and the content's width left of its buttons.
fn column_and_button(
    model: &Model,
    view: &View,
    x: f32,
    r: &Row,
    x_ofs: f32,
    x_limit: f32,
) -> (i32, i32, f32, f32) {
    let m = &model.m;
    let n = model.cols.len();
    let (mut x, mut col, mut col_width, mut limit) = (x, -1i32, 0.0f32, x_limit);
    for i in 0..n {
        col_width = view.width(i);
        if r.cells[i].expand_right {
            let mut plus = 1;
            while i + plus < n
                && !r.cells[i + plus].editable
                && r.cells[i + plus].mode == CELL_MODE_STRING
                && r.texts[i + plus].is_empty()
                && r.cells[i + plus].icon.is_none()
            {
                col_width += m.hsep + view.width(i + plus);
                plus += 1;
            }
        }
        if x < col_width {
            col = i as i32;
            break;
        }
        x -= col_width;
        limit -= col_width;
    }
    if col < 0 {
        return (-1, -1, x, col_width);
    }
    let c = col as usize;
    if c == 0 {
        let margin = x_ofs + m.item_margin;
        col_width -= margin;
        limit -= margin;
        x -= margin;
    } else {
        col_width -= m.hsep;
        limit -= m.hsep;
        x -= m.hsep;
    }
    let sizes = &r.button_sizes[c];
    if !view.rtl && !sizes.is_empty() {
        let bw: f32 = sizes
            .iter()
            .map(|&s| button_w(m, s) + m.button_margin)
            .sum();
        col_width = bw.max(limit.min(col_width));
    }
    let half = (m.button_margin as i32 / 2) as f32;
    for j in (0..sizes.len()).rev() {
        let w = button_w(m, sizes[j]);
        if x >= col_width - w - half - 1.0 {
            return (col, j as i32, x, col_width);
        }
        col_width -= w + m.button_margin;
    }
    (col, -1, x, col_width)
}

/// The content-space point under tree-space `p` (mirrored under RTL, less the panel offset
/// and the titles, plus the scroll), or `None` above the panel's top margin (Godot's test,
/// so the titles below that margin still find a row).
fn content_point(model: &Model, view: &View, p: [f32; 2]) -> Option<[f32; 2]> {
    let mut pos = p;
    if view.rtl {
        pos[0] = view.size[0] - pos[0] - 1.0;
    }
    pos[0] -= model.m.panel[0];
    pos[1] -= model.m.panel[1] + model.title_h;
    if pos[1] + model.m.panel[1] < 0.0 {
        return None;
    }
    Some([pos[0] + view.offset[0], pos[1] + view.offset[1]])
}

/// The row at content-space y `y` (the first row for any y above it).
fn row_at(model: &Model, y: f32) -> Option<&Row> {
    model.rows.iter().find(|r| y < r.y + r.h)
}

/// Godot's `_find_item_at_pos` for content-space `p`: the row and column there.
fn item_at(model: &Model, view: &View, p: [f32; 2]) -> Option<(usize, i32)> {
    let ri = model.rows.iter().position(|r| p[1] < r.y + r.h)?;
    let r = &model.rows[ri];
    let n = model.cols.len();
    let mut x = p[0];
    for i in 0..n {
        let mut w = view.width(i);
        if r.cells[i].expand_right {
            let mut plus = 1;
            while i + plus < n
                && !r.cells[i + plus].editable
                && r.cells[i + plus].mode == CELL_MODE_STRING
                && r.texts[i + plus].is_empty()
                && r.cells[i + plus].icon.is_none()
                && r.buttons[i + plus].is_empty()
            {
                w += model.m.hsep + view.width(i + plus);
                plus += 1;
            }
        }
        if x < w {
            return Some((ri, i as i32));
        }
        x -= w;
    }
    None
}

/// Godot's `_find_button_at_pos`: the item, column and button under tree-space `p`.
fn button_at(model: &Model, view: &View, p: [f32; 2]) -> Option<(Entity, i32, i32)> {
    let pos = content_point(model, view, p)?;
    let x_limit = view.content[2] + view.offset[0];
    if pos[0] > x_limit {
        return None;
    }
    let (ri, col) = item_at(model, view, pos)?;
    let r = &model.rows[ri];
    if r.buttons[col as usize].is_empty() {
        return Some((r.item, col, -1));
    }
    let (_, b, _, _) = column_and_button(model, view, pos[0], r, 0.0, x_limit);
    Some((r.item, col, b))
}

/// Godot's `get_item_at_position` without the bounds check: the item and column.
fn item_under(model: &Model, view: &View, p: [f32; 2]) -> Option<(Entity, i32)> {
    model.root?;
    let pos = content_point(model, view, p)?;
    let (ri, col) = item_at(model, view, pos)?;
    Some((model.rows[ri].item, col))
}

fn snapshot(registry: &Registry, t: Entity) -> Option<(Model, View, [Entity; 3])> {
    let parts = find_parts(registry, t)?;
    let model = Model::of(registry, t)?;
    let view = View::of(registry, t, &model, [parts[0], parts[1]]);
    Some((model, view, parts))
}

fn inside(view: &View, p: [f32; 2]) -> bool {
    p[0] >= 0.0 && p[1] >= 0.0 && p[0] < view.size[0] && p[1] < view.size[1]
}

/// The item of tree `t` at point `p` of its rect space (Godot's `get_item_at_position`).
pub fn tree_item_at_position(registry: &Registry, t: Entity, p: [f32; 2]) -> Option<Entity> {
    let (model, view, _) = snapshot(registry, t)?;
    if !inside(&view, p) {
        return None;
    }
    item_under(&model, &view, p).map(|x| x.0)
}

/// The column of tree `t` at point `p`, -1 for none (Godot's `get_column_at_position`).
pub fn tree_column_at_position(registry: &Registry, t: Entity, p: [f32; 2]) -> i32 {
    let Some((model, view, _)) = snapshot(registry, t) else {
        return -1;
    };
    if !inside(&view, p) {
        return -1;
    }
    item_under(&model, &view, p).map_or(-1, |x| x.1)
}

/// The id of the cell button of tree `t` at point `p`, -1 for none (Godot's
/// `get_button_id_at_position`).
pub fn tree_button_id_at_position(registry: &Registry, t: Entity, p: [f32; 2]) -> i32 {
    let Some((model, view, _)) = snapshot(registry, t) else {
        return -1;
    };
    if !inside(&view, p) {
        return -1;
    }
    match button_at(&model, &view, p) {
        Some((e, c, b)) if b >= 0 => model
            .row_of(e)
            .map_or(-1, |r| r.buttons[c as usize][b as usize].id),
        _ => -1,
    }
}

/// The rect of item `e` in its tree's rect space (Godot's `get_item_area_rect`): its whole
/// row with `col` -1, else the column's cell, or with `button` that button of the cell.
pub fn tree_item_rect(
    registry: &Registry,
    e: Entity,
    col: i32,
    button: i32,
) -> Result<[f32; 4], String> {
    let t = item_tree(registry, e).ok_or("the entity is no item of a tree")?;
    let (model, view, _) = snapshot(registry, t).ok_or("the tree is not laid out")?;
    let n = model.cols.len() as i32;
    if col != -1 && !(0..n).contains(&col) {
        return Err(format!("column {col} is out of range"));
    }
    let r = model.row_of(e).ok_or("the item is not shown")?;
    let y = r.y + model.title_h - view.offset[1] + model.m.panel[1];
    if col == -1 {
        return Ok([0.0, y, view.size[0], r.h]);
    }
    let c = col as usize;
    let accum: f32 = (0..c).map(|i| view.width(i)).sum();
    let w = view.width(c);
    let x = if view.rtl {
        view.size[0] - (accum - view.offset[0]) - w - model.m.panel[0]
    } else {
        accum - view.offset[0] + model.m.panel[0]
    };
    if button == -1 {
        return Ok([x, y, w, r.h]);
    }
    let sizes = &r.button_sizes[c];
    let b = usize::try_from(button)
        .ok()
        .filter(|&b| b < sizes.len())
        .ok_or_else(|| format!("cell {col} has no button {button}"))?;
    let m = &model.m;
    let mut ofs = x + w + m.button_margin;
    let mut rx = x;
    for j in (0..sizes.len()).rev() {
        let bw = button_w(m, sizes[j]);
        ofs -= bw + m.button_margin;
        if view.rtl {
            if j == b {
                return Ok([rx, y, bw, r.h]);
            }
            rx += bw + m.button_margin;
            continue;
        }
        if j == b {
            return Ok([ofs, y, bw, r.h]);
        }
    }
    Err(format!("cell {col} has no button {button}"))
}

// ---- drag and drop ----

/// The drag in progress, if any.
fn drag(registry: &Registry) -> UiDrag {
    let s = registry.find_singleton(UI);
    s.and_then(|s| registry.get::<UiDrag>(s))
        .copied()
        .unwrap_or_default()
}

/// Whether a drag is in progress and the tree shows where it would drop.
fn dropping(registry: &Registry, model: &Model) -> bool {
    model.cfg.drop_mode_flags != 0 && drag(registry).dragging
}

/// How deep item `e` is: its ancestors, without a hidden root.
fn depth(registry: &Registry, model: &Model, e: Entity) -> i32 {
    let mut d = 0;
    let mut at = item_parent(registry, e);
    while let Some(p) = at {
        if Some(p) == model.root && model.cfg.hide_root {
            break;
        }
        d += 1;
        at = item_parent(registry, p);
    }
    d
}

/// Godot's `_find_item_at_pos` with a drop mode: the item a drag at tree-space `p` would drop
/// on and its section (-1 before it, 0 on it, 1 after it, 2 as its first child). Pointing into
/// the indentation of an item's ancestors targets the ancestor at that depth, after it.
fn drop_at(
    registry: &Registry,
    t: Entity,
    model: &Model,
    view: &View,
    p: [f32; 2],
) -> Option<(Entity, i32)> {
    let flags = model.cfg.drop_mode_flags;
    if flags == 0 || model.root.is_none() || !inside(view, p) {
        return None;
    }
    let m = &model.m;
    let pos = content_point(model, view, p)?;
    let r = model
        .rows
        .iter()
        .find(|r| pos[1] >= r.y && pos[1] < r.y + r.h)?;
    let d = depth(registry, model, r.item);
    let target = if flags == TREE_DROP_ON_ITEM {
        d
    } else {
        ((pos[0] / m.item_margin.max(1.0) + 1.0).max(0.0) as i32).min(d)
    };
    let found = if target < d {
        let mut x = r.item;
        while depth(registry, model, x) > target {
            x = item_parent(registry, x)?;
        }
        item_parent(registry, x)?;
        (x, 1)
    } else {
        let (y, h) = (pos[1] - r.y, r.h);
        let mut start = d as f32 * m.item_margin;
        if !r.kids {
            start += if r.no_folding { m.hsep } else { m.item_margin };
        }
        let has_parent = item_parent(registry, r.item).is_some();
        let side = |below: bool| has_parent.then_some(if below { 1 } else { -1 });
        let section = match flags {
            TREE_DROP_ON_ITEM => Some(0),
            TREE_DROP_INBETWEEN => side(y >= h / 2.0),
            _ if pos[0] < start => side(!(y < h / 2.0 && d > 0)),
            _ if y < h / 4.0 => {
                let siblings = Some(r.item) != model.root && (d > 0 || model.cfg.hide_root);
                if siblings { side(false) } else { Some(0) }
            }
            _ if y >= h * 3.0 / 4.0 => {
                if r.kids {
                    Some(2)
                } else {
                    side(true)
                }
            }
            _ => Some(0),
        }?;
        (r.item, section)
    };
    // A drag of the tree's own selection drops nowhere inside a selected item.
    let d = drag(registry);
    if d.dragging && d.source == Some(t) {
        let mut at = item_parent(registry, found.0);
        while let Some(a) = at {
            if item_cells(registry, a)
                .iter()
                .any(|c| c.selectable && c.selected)
            {
                return None;
            }
            at = item_parent(registry, a);
        }
    }
    Some(found)
}

/// The item and section a drag at point `p` of tree `t` (its rect space) would drop on, with
/// the tree's drop mode; none without one.
pub fn tree_drop_target_at_position(
    registry: &Registry,
    t: Entity,
    p: [f32; 2],
) -> Option<(Entity, i32)> {
    let (model, view, _) = snapshot(registry, t)?;
    drop_at(registry, t, &model, &view, p)
}

/// The drop section at point `p` of tree `t` (Godot's `get_drop_section_at_position`): -1
/// before the item there, 0 on it, 1 after it, 2 as its first child, `TREE_DROP_NONE` where a
/// drag would not drop or without a drop mode.
pub fn tree_drop_section_at_position(registry: &Registry, t: Entity, p: [f32; 2]) -> i32 {
    tree_drop_target_at_position(registry, t, p).map_or(TREE_DROP_NONE, |x| x.1)
}

/// Each frame before layout, during a drag: where it would drop on tree `t`, unfolding a folded
/// row it rests on for `dragging_unfold_wait_msec`, and scrolling while the pointer is within
/// `scroll_border` of an edge (`scroll_speed` units a second per unit in the border).
fn drop_tick(registry: &mut Registry, t: Entity) {
    let d = drag(registry);
    let mut s = state(registry, t);
    if !d.dragging && s.drop_item.is_none() && s.drop_section == TREE_DROP_NONE {
        return;
    }
    let cfg = tree_config(registry, t).unwrap();
    let at = input::drag_pointer(registry);
    let p = if d.dragging {
        input::local_point(registry, t, at)
    } else {
        None
    };
    if d.dragging && d.source == Some(t) {
        s.deferred = None;
    }
    let found = p.and_then(|p| tree_drop_target_at_position(registry, t, p));
    let item = found.map(|x| x.0);
    let tm = now(registry);
    if item != s.drop_item {
        s.drop_item = item;
        s.drop_since = tm;
    }
    s.drop_section = found.map_or(TREE_DROP_NONE, |x| x.1);
    let wait = int(registry, t, "dragging_unfold_wait_msec") as f64 / 1000.0;
    let unfold = item.filter(|_| {
        cfg.enable_drag_unfolding && matches!(s.drop_section, 0 | 2) && tm - s.drop_since >= wait
    });
    if unfold.is_some() {
        s.drop_since = f64::INFINITY;
    }
    put(registry, t, s);
    if let Some(e) = unfold {
        let _ = collapse(registry, e, false, events::CAUSE_POINTER);
    }
    let speed = int(registry, t, "scroll_speed");
    let (Some(p), Some([v, h, _])) = (p.filter(|_| speed > 0.0), find_parts(registry, t)) else {
        return;
    };
    let size = size_of(registry, t);
    let b = int(registry, t, "scroll_border");
    if p[0] < -b || p[1] < -b || p[0] >= size[0] + b || p[1] >= size[1] + b {
        return;
    }
    let edge = |x: f32, w: f32| {
        if x.abs() < (x - w).abs() && x.abs() < b {
            x - b
        } else if (x - w).abs() < b {
            x - (w - b)
        } else {
            0.0
        }
    };
    let core = registry.find_singleton(luna_ecs::CORE);
    let delta = core
        .and_then(|c| registry.get::<luna_ecs::Time>(c))
        .map_or(0.0, |t| t.delta) as f32;
    let scroll = tree_scroll(registry, t);
    let by = [edge(p[0], size[0]), edge(p[1], size[1])].map(|o| o * speed * delta);
    for (bar, i) in [(h, 0), (v, 1)] {
        if by[i] != 0.0 {
            let to = (scroll[i] + by[i]) as f64;
            let _ = range::set(registry, bar, to, Some(events::CAUSE_POINTER));
        }
    }
}

/// Where a drag would drop on the content part of tree `t` (its own space): on items only an
/// outline of the row's first cell, else a line before or after the row (after its shown
/// children), or below it from its fold arrow for a drop into it.
fn drop_indicator(registry: &Registry, t: Entity, model: &Model, view: &View, d: &mut DrawList) {
    let s = state(registry, t);
    let Some(r) = s
        .drop_item
        .and_then(|e| model.row_of(e))
        .filter(|_| dropping(registry, model))
    else {
        return;
    };
    let m = &model.m;
    let clip = view.clip(model);
    let draw_x = view.draw_ofs(model)[0];
    let y = row_y(model, view, r);
    let fold = |no_folding: bool, arrow: f32| {
        if no_folding {
            m.hsep
        } else {
            m.item_margin - arrow * 0.5
        }
    };
    let mirror_x = |x: f32| if view.rtl { view.size[0] - x } else { x };
    let line = |d: &mut DrawList, x0: f32, x1: f32, y: f32, color: [f32; 4], w: f32| {
        let (a, b) = (mirror_x(x0) - clip[0], mirror_x(x1) - clip[0]);
        d.line([a, y - clip[1]], [b, y - clip[1]], color, w, false);
    };
    if model.cfg.drop_mode_flags == TREE_DROP_ON_ITEM {
        let c = color(registry, t, "drop_on_item_color");
        let w = int(registry, t, "children_hl_line_width");
        let x0 = r.x + fold(r.no_folding, 0.0) - view.offset[0] + draw_x;
        let x1 = x0 + view.width(0) - (r.x + fold(r.no_folding, 0.0));
        line(d, x0, x1, y, c, w);
        line(d, x0, x1, y + r.h, c, w);
        for x in [x0, x1] {
            let x = mirror_x(x) - clip[0];
            d.line([x, y - clip[1]], [x, y + r.h - clip[1]], c, w, false);
        }
        return;
    }
    let c = color(registry, t, "drop_position_color");
    let w = int(registry, t, "parent_hl_line_width");
    let arrow = icon_size(registry, t, "arrow")[0];
    let at = model.rows.iter().position(|x| x.item == r.item).unwrap();
    let below: f32 = model.rows[at + 1..]
        .iter()
        .take_while(|x| x.x > r.x)
        .map(|x| x.h)
        .sum();
    let end = (0..model.cols.len()).map(|i| view.width(i)).sum::<f32>() - view.offset[0] + draw_x;
    match s.drop_section {
        0 | 2 => {
            let x = r.x + fold(r.no_folding, arrow) - view.offset[0] + draw_x;
            let extra = if s.drop_section == 0 { below } else { 0.0 };
            line(d, x, end, y + r.h + extra, c, w);
        }
        section => {
            let Some(parent) = item_parent(registry, r.item) else {
                return;
            };
            let no_folding = model.cfg.hide_folding || row(registry, parent).disable_folding;
            let x = r.x - m.item_margin + fold(no_folding, arrow) - view.offset[0] + draw_x;
            let ly = if section == 1 { y + r.h + below } else { y };
            line(d, x, end, ly, c, w);
        }
    }
}

// ---- input ----

fn pointer_cause(r: &InputEvent) -> u32 {
    if r.cause == INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_POINTER
    }
}

fn key_cause(r: &InputEvent) -> u32 {
    if r.cause == INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_KEY
    }
}

/// Godot's `_determine_hovered_item` at tree-space `p`.
fn hover(registry: &mut Registry, t: Entity, model: &Model, view: &View, p: [f32; 2]) {
    let mut s = state(registry, t);
    s.hovered_title = -1;
    if model.cfg.column_titles_visible {
        let mut pos = p;
        if view.rtl {
            pos[0] = view.size[0] - pos[0] - 1.0;
        }
        pos[0] -= model.m.panel[0];
        pos[1] -= model.m.panel[1] + model.title_h;
        if pos[1] < 0.0 && pos[1] >= -model.title_h {
            pos[0] += view.offset[0];
            let mut len = 0.0;
            for c in 0..model.cols.len() {
                len += view.width(c);
                if pos[0] < len {
                    s.hovered_title = c as i32;
                    s.hovered_button = -1;
                    break;
                }
            }
        }
    }
    if model.root.is_some() && p[1] >= 0.0 {
        let found = button_at(model, view, p);
        s.hovered = found.map(|x| x.0);
        s.hovered_column = found.map_or(-1, |x| x.1);
        s.hovered_button = found.map_or(-1, |x| x.2);
    }
    put(registry, t, s);
}

/// Pointer input on tree `e` (Godot's `gui_input` for the mouse): motion tracks the hovered
/// cell, presses fold, select and press buttons, releases finish them, the wheel and pan
/// gestures scroll. Returns whether it took the event.
pub(crate) fn pointer(registry: &mut Registry, e: Entity, r: &InputEvent, at: [f32; 2]) -> bool {
    if registry.get::<UiTree>(e).is_none() {
        return false;
    }
    let Some(p) = input::local_point(registry, e, at) else {
        return false;
    };
    let Some((model, view, [v, h, _])) = snapshot(registry, e) else {
        return false;
    };
    let cause = pointer_cause(r);
    match r.kind {
        INPUT_POINTER_MOVED => {
            hover(registry, e, &model, &view, p);
            range_drag(registry, e, p, cause);
            false
        }
        INPUT_MOUSE_BUTTON => {
            let button = button_index(registry, r.code);
            if button != 1 && button != 2 {
                return false;
            }
            if r.flags & INPUT_PRESSED == 0 {
                release(registry, e, &model, &view, button, p, cause);
            } else {
                press(registry, e, &model, &view, button, p, at, cause);
            }
            false
        }
        INPUT_WHEEL => {
            let shift = modifiers(registry) & MOD_SHIFT != 0;
            let mut moved = false;
            let mut by = |registry: &mut Registry, horizontal: bool, pages: f64| {
                let bar = if horizontal { h } else { v };
                let rg = registry.get::<UiRange>(bar).copied().unwrap_or_default();
                let to = rg.value + rg.page * pages;
                moved |= range::set(registry, bar, to, Some(cause)).unwrap_or(false);
            };
            if r.dy != 0.0 {
                by(registry, shift, -r.dy as f64 / 8.0);
            }
            if r.dx != 0.0 {
                by(registry, !shift, r.dx as f64 / 8.0);
            }
            moved
        }
        INPUT_PAN => {
            let mut moved = false;
            let dx = if view.rtl { -r.dx } else { r.dx };
            for (bar, d) in [(v, r.dy), (h, dx)] {
                let rg = registry.get::<UiRange>(bar).copied().unwrap_or_default();
                let to = rg.value + rg.page * d as f64 / 8.0;
                moved |= range::set(registry, bar, to, Some(cause)).unwrap_or(false);
            }
            moved
        }
        _ => false,
    }
}

fn clear_search(registry: &mut Registry, t: Entity) {
    let id = registry.register_blob(SEARCH_BLOB);
    if registry.blob(t, id).is_some_and(|b| !b.is_empty()) {
        registry.set_blob(t, id, vec![]);
    }
}

fn count_selected(registry: &Registry, t: Entity) -> usize {
    let mut n = 0;
    let mut at = tree_root(registry, t);
    while let Some(e) = at {
        n += item_cells(registry, e)
            .iter()
            .filter(|c| c.selectable && c.selected)
            .count();
        at = next_in_tree(registry, e, false);
    }
    n
}

fn cursor_event(registry: &mut Registry, t: Entity, kind: &str, cause: u32) {
    let c = tree_cursor(registry, t);
    let col = c.map_or(-1, |c| c.1 as i64);
    emit(registry, t, kind, cause, c.map(|c| c.0), [col, 0], [0.0; 2]);
}

/// A left or right press at tree-space `p` (Godot's press handling and
/// `propagate_mouse_event`, in their order).
#[allow(clippy::too_many_arguments)]
fn press(
    registry: &mut Registry,
    t: Entity,
    model: &Model,
    view: &View,
    button: i64,
    p: [f32; 2],
    at: [f32; 2],
    cause: u32,
) {
    let cfg = model.cfg;
    let mut s = state(registry, t);
    let tm = now(registry);
    let mut double = false;
    if button == 1 {
        let near = (at[0] - s.click_at[0]).hypot(at[1] - s.click_at[1]) < DOUBLE_CLICK_DISTANCE;
        double = s.clicked && tm - s.click_time < DOUBLE_CLICK_TIME && near;
        s.clicked = !double;
        (s.click_time, s.click_at) = (tm, at);
    } else {
        s.clicked = false;
    }
    s.pressed_item = None;
    s.pressed_title = -1;
    s.pressed_button = -1;
    put(registry, t, s);
    let mut pos = p;
    if view.rtl {
        pos[0] = view.size[0] - pos[0] - 1.0;
    }
    pos[0] -= model.m.panel[0];
    pos[1] -= model.m.panel[1];
    if cfg.column_titles_visible {
        pos[1] -= model.title_h;
        if pos[1] < 0.0 {
            pos[0] += view.offset[0];
            let mut len = 0.0;
            for c in 0..model.cols.len() {
                len += view.width(c);
                if pos[0] < len {
                    let s = state(registry, t);
                    put(
                        registry,
                        t,
                        UiTreeState {
                            pressed_title: c as i32,
                            ..s
                        },
                    );
                    break;
                }
            }
            return;
        }
    }
    let empty = |registry: &mut Registry| {
        emit(registry, t, "empty_clicked", cause, None, [0, button], p);
    };
    let Some(root) = model.root else {
        empty(registry);
        return;
    };
    if cfg.hide_root && item_children(registry, root).is_empty() {
        empty(registry);
        return;
    }
    let pp = [pos[0] + view.offset[0], pos[1] + view.offset[1]];
    let x_limit = view.content[2] + view.offset[0];
    let mut handled = false;
    let mut activated = false;
    if pp[0] <= x_limit {
        match row_at(model, pp[1]) {
            Some(r) => {
                (handled, activated) =
                    row_press(registry, t, model, view, r, button, pp, p, double, cause);
            }
            None if row(registry, root).visible => empty(registry),
            None => {}
        }
    }
    let shift = modifiers(registry) & MOD_SHIFT != 0;
    let command = command_held(registry);
    let on_button = state(registry, t).pressed_item.is_some();
    if double && !on_button && item_under(model, view, p).is_some() {
        cursor_event(registry, t, "item_icon_double_clicked", cause);
    }
    if button == 2 {
        return;
    }
    if !handled && item_under(model, view, p).is_none() && !shift && !command {
        emit(
            registry,
            t,
            "nothing_selected",
            cause,
            None,
            [0; 2],
            [0.0; 2],
        );
    }
    if activated {
        cursor_event(registry, t, "item_activated", cause);
    }
}

/// A press on row `r` at content-space `pp`; returns whether a cell took it and whether it
/// activates the item.
#[allow(clippy::too_many_arguments)]
fn row_press(
    registry: &mut Registry,
    t: Entity,
    model: &Model,
    view: &View,
    r: &Row,
    button: i64,
    pp: [f32; 2],
    p: [f32; 2],
    double: bool,
    cause: u32,
) -> (bool, bool) {
    let cfg = model.cfg;
    let shift = modifiers(registry) & MOD_SHIFT != 0;
    let fold = |registry: &mut Registry| {
        let collapsed = !row(registry, r.item).collapsed;
        let _ = if cfg.enable_recursive_folding && shift {
            collapse_recursive(registry, r.item, collapsed, cause)
        } else {
            collapse(registry, r.item, collapsed, cause)
        };
    };
    if r.kids && !r.no_folding && pp[0] < r.x + model.m.item_margin {
        fold(registry);
        return (false, false);
    }
    let x_limit = view.content[2] + view.offset[0];
    let (col, b, cx, col_width) = column_and_button(model, view, pp[0], r, r.x, x_limit);
    if col < 0 {
        return (false, false);
    }
    let c = col as usize;
    let cell = r.cells[c];
    if b >= 0 {
        let bt = r.buttons[c][b as usize];
        if bt.disabled || item_under(model, view, p).is_none() {
            return (false, false);
        }
        let s = state(registry, t);
        put(
            registry,
            t,
            UiTreeState {
                pressed_item: Some(r.item),
                pressed_column: col,
                pressed_button: b,
                pressed_id: bt.id,
                pressed_at: p,
                ..s
            },
        );
        return (false, false);
    }
    if !r.no_folding && !cell.editable && !cell.selectable && r.kids {
        fold(registry);
        return (false, false);
    }
    let already = cell.selected;
    let already_cursor = tree_cursor(registry, t) == Some((r.item, col));
    if button == 1 || button == 2 && cfg.allow_rmb_select {
        if double
            && (!cell.editable || cell.mode == CELL_MODE_CUSTOM || cell.mode == CELL_MODE_ICON)
        {
            clear_search(registry, t);
            return (false, true);
        }
        if cell.selectable {
            let multi = cfg.select_mode == TREE_SELECT_MULTI;
            let command = command_held(registry);
            let mouse = |registry: &mut Registry| {
                let i = [col as i64, button];
                emit(
                    registry,
                    t,
                    "item_mouse_selected",
                    cause,
                    Some(r.item),
                    i,
                    p,
                );
            };
            let multi_ev = |registry: &mut Registry, on: i64| {
                let i = [col as i64, on];
                emit(
                    registry,
                    t,
                    "multi_selected",
                    cause,
                    Some(r.item),
                    i,
                    [0.0; 2],
                );
            };
            if multi && command {
                if cell.selected && button == 1 {
                    deselect_as(registry, t, &cfg, r.item, c);
                    multi_ev(registry, 0);
                } else {
                    select_cell_as(registry, t, &cfg, r.item, c, true, cause);
                    multi_ev(registry, 1);
                    mouse(registry);
                }
            } else {
                let cursor = state(registry, t).cursor;
                if multi && shift && cursor.is_some() && cursor != Some(r.item) {
                    select_range(registry, t, &cfg, r.item, c, cause);
                    mouse(registry);
                } else if multi && count_selected(registry, t) > 1 && button != 2 {
                    if !already {
                        select_alone(registry, t, &cfg, r.item, c, cause);
                    }
                    let s = state(registry, t);
                    put(
                        registry,
                        t,
                        UiTreeState {
                            deferred: Some(r.item),
                            deferred_column: col,
                            ..s
                        },
                    );
                } else {
                    if button != 2 || !cell.selected {
                        select_alone(registry, t, &cfg, r.item, c, cause);
                    }
                    mouse(registry);
                }
            }
        }
    }
    if !cell.editable {
        return (false, false);
    }
    // Godot's editing by mode: what the press edits now, and whether its release opens the
    // editor.
    let selected = item_cell(registry, r.item, col).map_or(cell.selected, |c| c.selected);
    let mut bring = if cfg.allow_reselect {
        selected && already
    } else {
        selected
    };
    let multi = cfg.select_mode == TREE_SELECT_MULTI;
    let focusing = !state(registry, t).focus_seen;
    let edited = |registry: &mut Registry| {
        let i = [col as i64, 0];
        emit(registry, t, "item_edited", cause, Some(r.item), i, [0.0; 2]);
        let i = [col as i64, button];
        emit(
            registry,
            t,
            "custom_item_clicked",
            cause,
            Some(r.item),
            i,
            [0.0; 2],
        );
    };
    match cell.mode {
        CELL_MODE_STRING => bring &= !(multi && (focusing || !already_cursor)),
        CELL_MODE_CHECK => {
            let _ = set_item_checked(registry, r.item, col, !cell.checked);
            edited(registry);
            return (true, false);
        }
        CELL_MODE_RANGE if !r.texts[c].is_empty() => {
            super::tree_edit::open_menu(registry, t, r.item, c);
            return (true, false);
        }
        CELL_MODE_RANGE => {
            if cx >= col_width - r.h / 2.0 {
                let up = pp[1] - r.y < r.h / 2.0;
                let value = match button {
                    1 => {
                        let s = state(registry, t);
                        if s.range_item.is_some() && s.range_up != up {
                            return (true, false);
                        }
                        put(
                            registry,
                            t,
                            UiTreeState {
                                range_item: Some(r.item),
                                range_column: col,
                                range_up: up,
                                range_time: now(registry) + RANGE_REPEAT_DELAY,
                                ..s
                            },
                        );
                        cell.value + if up { cell.step } else { -cell.step }
                    }
                    _ if up => cell.max,
                    _ => cell.min,
                };
                let _ = set_item_range(registry, r.item, col, value);
                edited(registry);
                return (true, false);
            }
            bring &= !(multi && focusing);
        }
        CELL_MODE_ICON => bring = false,
        _ => {
            let arrow_w = icon_size(registry, t, "select_arrow")[0];
            let on_arrow = cx > col_width - arrow_w;
            if on_arrow || !cell.custom_button {
                let arrow = cx >= col_width - r.h / 2.0;
                super::tree_edit::custom_popup(registry, t, r.item, c, arrow, cause);
            }
            if !cell.custom_button || !on_arrow {
                edited(registry);
            }
            return (true, false);
        }
    }
    if !bring || button != 1 {
        return (false, false);
    }
    let s = state(registry, t);
    put(
        registry,
        t,
        UiTreeState {
            edit_press: true,
            edit_item: Some(r.item),
            edit_column: col,
            edit_at: p,
            ..s
        },
    );
    (true, false)
}

/// Steps a held spinner of a numeric range cell again once its repeat time came (Godot's
/// range click timer: first after 0.6 s, then every 0.05 s).
fn repeat_spinner(registry: &mut Registry, t: Entity) {
    let s = state(registry, t);
    let Some(e) = s.range_item.filter(|_| now(registry) >= s.range_time) else {
        return;
    };
    put(
        registry,
        t,
        UiTreeState {
            range_time: s.range_time + RANGE_REPEAT,
            ..s
        },
    );
    let Ok(cell) = item_cell(registry, e, s.range_column) else {
        return;
    };
    let step = if s.range_up { cell.step } else { -cell.step };
    let _ = set_item_range(registry, e, s.range_column, cell.value + step);
    let i = [s.range_column as i64, 0];
    emit(
        registry,
        t,
        "item_edited",
        events::CAUSE_POINTER,
        Some(e),
        i,
        [0.0; 2],
    );
    let i = [s.range_column as i64, 1];
    emit(
        registry,
        t,
        "custom_item_clicked",
        events::CAUSE_POINTER,
        Some(e),
        i,
        [0.0; 2],
    );
}

/// Pointer motion at tree-space `p` while a press on a numeric range cell waits for its
/// release: past 2 units it drags the value, `step · |dy|^1.8 · 0.1` per motion (up raises).
fn range_drag(registry: &mut Registry, t: Entity, p: [f32; 2], cause: u32) {
    let s = state(registry, t);
    let Some(e) = s.edit_item.filter(|_| s.edit_press) else {
        return;
    };
    let Ok(cell) = item_cell(registry, e, s.edit_column) else {
        return;
    };
    if cell.mode != CELL_MODE_RANGE {
        return;
    }
    let mut n = s;
    if !s.range_drag {
        if (p[0] - s.edit_at[0]).hypot(p[1] - s.edit_at[1]) <= 2.0 {
            return;
        }
        n.range_drag = true;
        n.range_value = cell.value;
    } else {
        let dy = -(p[1] - s.edit_at[1]) as f64;
        let diff = dy.abs().powf(1.8) * dy.signum() * 0.1;
        n.range_value = (n.range_value + cell.step * diff).clamp(cell.min, cell.max);
        let _ = set_item_range(registry, e, s.edit_column, n.range_value);
        let i = [s.edit_column as i64, 0];
        emit(registry, t, "item_edited", cause, Some(e), i, [0.0; 2]);
    }
    n.edit_at = p;
    put(registry, t, n);
}

/// A left release ends a press waiting to edit: a range drag ends, else the editor opens when
/// the release is on the cursor cell past its icon (Godot's `pressing_for_editor`); a release
/// on the icon, or on a cell that does not edit, reports `item_icon_double_clicked`.
fn release_editing(registry: &mut Registry, t: Entity, view: &View, p: [f32; 2], cause: u32) {
    let s = state(registry, t);
    put(
        registry,
        t,
        UiTreeState {
            range_item: None,
            edit_press: false,
            range_drag: false,
            ..s
        },
    );
    if !s.edit_press || s.range_drag {
        return;
    }
    let Some((e, col)) = tree_cursor(registry, t) else {
        return;
    };
    let c = col.max(0) as usize;
    let mut on_cell = false;
    if let Some(mut rect) = cell_editor_rect(registry, t, e, c, true) {
        let cell = item_cell(registry, e, col).unwrap_or_default();
        let icon_w = if has_icon(registry, &cell) {
            Metrics::of(registry, t).cell_icon(registry, &cell)[0]
        } else {
            0.0
        };
        let mut x = p[0];
        if view.rtl {
            rect[0] = view.size[0] - rect[0] - rect[2];
            x = view.size[0] - (x + icon_w);
        } else {
            x -= icon_w;
        }
        on_cell =
            x >= rect[0] && x < rect[0] + rect[2] && p[1] >= rect[1] && p[1] < rect[1] + rect[3];
    }
    if !on_cell || !edit(registry, t, cause).unwrap_or(false) {
        cursor_event(registry, t, "item_icon_double_clicked", cause);
    }
}

/// A left or right release at tree-space `p`: a title click, the deferred single selection, a
/// cell button click.
fn release(
    registry: &mut Registry,
    t: Entity,
    model: &Model,
    view: &View,
    button: i64,
    p: [f32; 2],
    cause: u32,
) {
    if model.cfg.column_titles_visible {
        let mut pos = p;
        if view.rtl {
            pos[0] = view.size[0] - pos[0] - 1.0;
        }
        pos[0] -= model.m.panel[0];
        pos[1] -= model.m.panel[1] + model.title_h;
        if pos[1] < 0.0 {
            pos[0] += view.offset[0];
            let mut len = 0.0;
            for c in 0..model.cols.len() {
                len += view.width(c);
                if pos[0] < len {
                    let i = [c as i64, button];
                    emit(
                        registry,
                        t,
                        "column_title_clicked",
                        cause,
                        None,
                        i,
                        [0.0; 2],
                    );
                    break;
                }
            }
        }
    }
    let mut s = state(registry, t);
    if button == 1
        && let Some(d) = s.deferred.take()
    {
        put(registry, t, s);
        let col = s.deferred_column.max(0) as usize;
        select_alone(registry, t, &model.cfg, d, col, cause);
        s = state(registry, t);
    }
    if button == 1 {
        release_editing(registry, t, view, p, cause);
        s = state(registry, t);
    }
    if let Some(item) = s.pressed_item {
        let then = item_under(model, view, s.pressed_at).map(|x| x.0);
        if then == Some(item)
            && let Some((e, c, b)) = button_at(model, view, p)
            && e == item
            && c == s.pressed_column
            && b == s.pressed_button
        {
            let i = [c as i64, s.pressed_id as i64];
            emit(
                registry,
                t,
                "button_clicked",
                cause,
                Some(item),
                i,
                [button as f32, 0.0],
            );
        }
    }
    let s = state(registry, t);
    put(
        registry,
        t,
        UiTreeState {
            pressed_item: None,
            pressed_column: -1,
            pressed_button: -1,
            pressed_id: -1,
            pressed_title: -1,
            ..s
        },
    );
}

/// The character a key record types, for the type-ahead search.
fn typed(registry: &Registry, r: &InputEvent) -> Option<char> {
    if r.kind != INPUT_KEY || r.flags & (MOD_CTRL | MOD_META | MOD_ALT) != 0 {
        return None;
    }
    let name = registry.symbol_name(Symbol(r.key))?;
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if !c.is_control() => Some(c),
        _ => None,
    }
}

/// Key input on focused tree `e` (Godot's `gui_input` for keys): arrows move the cursor, fold
/// and unfold, Shift extends a multiple selection, pages move ten rows, `ui_select` toggles,
/// `ui_accept` edits a check cell or activates, `ui_menu` reports a right click, and typed
/// characters nothing took search. `matches(name)` tells whether the record is that action.
/// Returns whether it took the record.
pub(crate) fn key(
    registry: &mut Registry,
    e: Entity,
    r: &InputEvent,
    matches: &mut dyn FnMut(&mut Registry, &str) -> bool,
) -> bool {
    let Ok(cfg) = tree_config(registry, e) else {
        return false;
    };
    let pressed = r.flags & INPUT_PRESSED != 0;
    if r.kind == INPUT_KEY && !pressed && registry.symbol_name(Symbol(r.key)) == Some("Shift") {
        let s = state(registry, e);
        put(
            registry,
            e,
            UiTreeState {
                shift_anchor: None,
                ..s
            },
        );
    }
    if !pressed {
        return false;
    }
    let cause = key_cause(r);
    let shift = r.flags & MOD_SHIFT != 0;
    let command_bit = if luna_platform::command_is_meta() {
        MOD_META
    } else {
        MOD_CTRL
    };
    let command = r.flags & command_bit != 0;
    let (right, left) = if is_rtl(registry, e) {
        ("ui_left", "ui_right")
    } else {
        ("ui_right", "ui_left")
    };
    let n = columns(registry, e) as i32;
    let row_mode = cfg.select_mode == TREE_SELECT_ROW;
    let multi = cfg.select_mode == TREE_SELECT_MULTI;
    let cursor = tree_cursor(registry, e);
    let accepted = if matches(registry, right) {
        match cursor {
            Some((it, col)) if col < n => {
                let kids = !item_children(registry, it).is_empty();
                if shift {
                    let _ = collapse_recursive(registry, it, false, cause);
                    false
                } else if !row_mode {
                    go_right(registry, e, &cfg, it, col, cause);
                    true
                } else if kids && row(registry, it).collapsed {
                    let _ = collapse(registry, it, false, cause);
                    false
                } else {
                    go_down(registry, e, &cfg, cause)
                }
            }
            _ => false,
        }
    } else if matches(registry, left) {
        match cursor {
            Some((it, col)) if col >= 0 => {
                let kids = !item_children(registry, it).is_empty();
                if shift {
                    let _ = collapse_recursive(registry, it, true, cause);
                    false
                } else if !row_mode {
                    go_left(registry, e, &cfg, it, col, cause);
                    true
                } else if kids && !row(registry, it).collapsed {
                    let _ = collapse(registry, it, true, cause);
                    false
                } else {
                    go_up(registry, e, &cfg, cause)
                }
            }
            _ => false,
        }
    } else if !command && matches(registry, "ui_up") {
        match cursor {
            Some((it, _)) if shift && multi => {
                let to = prev_visible_item(registry, it, false);
                shift_range(registry, e, to, cause);
                true
            }
            _ => go_up(registry, e, &cfg, cause),
        }
    } else if !command && matches(registry, "ui_down") {
        match cursor {
            Some((it, _)) if shift && multi => {
                let to = next_visible_item(registry, it, false);
                shift_range(registry, e, to, cause);
                true
            }
            _ => go_down(registry, e, &cfg, cause),
        }
    } else if matches(registry, "ui_menu") {
        if cfg.allow_rmb_select
            && let Some((it, col)) = cursor
        {
            let at = tree_item_rect(registry, it, -1, -1).map_or([0.0; 2], |r| [r[0], r[1]]);
            emit(
                registry,
                e,
                "item_mouse_selected",
                cause,
                Some(it),
                [col as i64, 2],
                at,
            );
        }
        true
    } else if matches(registry, "ui_page_down") {
        page(registry, e, &cfg, true, cause);
        false
    } else if matches(registry, "ui_page_up") {
        page(registry, e, &cfg, false, cause);
        false
    } else if matches(registry, "ui_select") {
        if multi {
            let Some((it, col)) = cursor else {
                return false;
            };
            let c = col.max(0) as usize;
            if is_cell_selected(registry, it, col) {
                deselect_as(registry, e, &cfg, it, c);
                emit(
                    registry,
                    e,
                    "multi_selected",
                    cause,
                    Some(it),
                    [col as i64, 0],
                    [0.0; 2],
                );
            } else if cell_selectable(registry, it, col) {
                select_cell_as(registry, e, &cfg, it, c, true, cause);
                emit(
                    registry,
                    e,
                    "multi_selected",
                    cause,
                    Some(it),
                    [col as i64, 1],
                    [0.0; 2],
                );
            }
        }
        true
    } else if matches(registry, "ui_accept") {
        if let Some((it, col)) = cursor
            && !edit(registry, e, cause).unwrap_or(false)
        {
            emit(
                registry,
                e,
                "item_activated",
                cause,
                Some(it),
                [col as i64, 0],
                [0.0; 2],
            );
            clear_search(registry, e);
        }
        true
    } else {
        false
    };
    if accepted || !cfg.allow_search || r.kind != INPUT_KEY || command {
        return accepted;
    }
    let Some(root) = tree_root(registry, e) else {
        return false;
    };
    if cfg.hide_root && next_visible_item(registry, root, false).is_none() {
        return false;
    }
    match typed(registry, r) {
        Some(c) => search(registry, e, &cfg, c, cause),
        None => {
            if registry.symbol_name(Symbol(r.key)) != Some("Shift") {
                let s = state(registry, e);
                put(
                    registry,
                    e,
                    UiTreeState {
                        search_time: 0.0,
                        ..s
                    },
                );
            }
        }
    }
    false
}

fn set_cursor(registry: &mut Registry, t: Entity, item: Option<Entity>, col: i32) {
    let s = state(registry, t);
    put(
        registry,
        t,
        UiTreeState {
            cursor: item,
            cursor_column: col,
            ..s
        },
    );
}

fn cell_selectable(registry: &Registry, e: Entity, col: i32) -> bool {
    item_cell(registry, e, col).is_ok_and(|c| c.selectable)
}

/// Godot's `_go_up`: the cursor moves to the previous shown row (the last one without a
/// cursor); outside multi mode past rows whose cell cannot be selected, selecting it.
fn go_up(registry: &mut Registry, t: Entity, cfg: &UiTree, cause: u32) -> bool {
    let prev = match tree_cursor(registry, t) {
        Some((it, _)) => prev_visible_item(registry, it, false),
        None => {
            let s = state(registry, t);
            put(
                registry,
                t,
                UiTreeState {
                    cursor_column: 0,
                    ..s
                },
            );
            last_tree_item(registry, t)
        }
    };
    step_to(registry, t, cfg, prev, false, cause)
}

/// Godot's `_go_down`: the cursor moves to the next shown row (the first one without a
/// cursor).
fn go_down(registry: &mut Registry, t: Entity, cfg: &UiTree, cause: u32) -> bool {
    let next = match tree_cursor(registry, t) {
        Some((it, _)) => next_visible_item(registry, it, false),
        None => tree_root(registry, t).and_then(|r| {
            if cfg.hide_root {
                next_visible_item(registry, r, false)
            } else {
                Some(r)
            }
        }),
    };
    step_to(registry, t, cfg, next, true, cause)
}

fn step_to(
    registry: &mut Registry,
    t: Entity,
    cfg: &UiTree,
    to: Option<Entity>,
    down: bool,
    cause: u32,
) -> bool {
    let col = state(registry, t).cursor_column.max(0);
    let mut to = to;
    if cfg.select_mode == TREE_SELECT_MULTI {
        let Some(it) = to else {
            return false;
        };
        set_cursor(registry, t, Some(it), col);
        emit(
            registry,
            t,
            "cell_selected",
            cause,
            Some(it),
            [col as i64, 0],
            [0.0; 2],
        );
    } else {
        while let Some(it) = to
            && !cell_selectable(registry, it, col)
        {
            to = if down {
                next_visible_item(registry, it, false)
            } else {
                prev_visible_item(registry, it, false)
            };
        }
        let Some(it) = to else {
            return false;
        };
        select_cell_as(registry, t, cfg, it, col as usize, true, cause);
    }
    request_cursor_visible(registry, t);
    true
}

/// Godot's `_go_right`.
fn go_right(registry: &mut Registry, t: Entity, cfg: &UiTree, it: Entity, col: i32, cause: u32) {
    let n = columns(registry, t) as i32;
    if col == n - 1 {
        let kids = !item_children(registry, it).is_empty();
        if kids && row(registry, it).collapsed {
            let _ = collapse(registry, it, false, cause);
        } else if next_visible_item(registry, it, false).is_some() {
            set_cursor(registry, t, Some(it), 0);
            go_down(registry, t, cfg, cause);
        }
    } else if cfg.select_mode == TREE_SELECT_MULTI {
        set_cursor(registry, t, Some(it), col + 1);
        let i = [col as i64 + 1, 0];
        emit(registry, t, "cell_selected", cause, Some(it), i, [0.0; 2]);
    } else {
        select_cell_as(registry, t, cfg, it, col as usize + 1, true, cause);
    }
    request_cursor_visible(registry, t);
}

/// Godot's `_go_left`.
fn go_left(registry: &mut Registry, t: Entity, cfg: &UiTree, it: Entity, col: i32, cause: u32) {
    let n = columns(registry, t) as i32;
    if col == 0 {
        let kids = !item_children(registry, it).is_empty();
        if kids && !row(registry, it).collapsed {
            let _ = collapse(registry, it, true, cause);
        } else if n == 1 {
            let root = tree_root(registry, t);
            if let Some(p) = item_parent(registry, it)
                && cell_selectable(registry, p, col)
                && !(cfg.hide_root && Some(p) == root)
            {
                select_alone(registry, t, cfg, p, col as usize, cause);
            }
        } else if prev_visible_item(registry, it, false).is_some() {
            set_cursor(registry, t, Some(it), n - 1);
            go_up(registry, t, cfg, cause);
        }
    } else if cfg.select_mode == TREE_SELECT_MULTI {
        set_cursor(registry, t, Some(it), col - 1);
        let i = [col as i64 - 1, 0];
        emit(registry, t, "cell_selected", cause, Some(it), i, [0.0; 2]);
    } else {
        select_cell_as(registry, t, cfg, it, col as usize - 1, true, cause);
    }
    request_cursor_visible(registry, t);
}

/// Godot's `_shift_select_range`: selects the shown cells between the anchor and `to` in the
/// cursor's column, deselects the others, in tree order; `to` takes the cursor.
fn shift_range(registry: &mut Registry, t: Entity, to: Option<Entity>, cause: u32) {
    let s = state(registry, t);
    let Some(cursor) = s.cursor else {
        return;
    };
    let to = to.unwrap_or(cursor);
    let col = s.cursor_column;
    let anchor = s.shift_anchor.unwrap_or(cursor);
    put(
        registry,
        t,
        UiTreeState {
            shift_anchor: Some(anchor),
            ..s
        },
    );
    let cfg = tree_config(registry, t).unwrap();
    let c = col.max(0) as usize;
    let mut in_range = false;
    let mut at = tree_root(registry, t);
    while let Some(e) = at {
        let edge = e == anchor || e == to;
        if edge {
            in_range = !in_range;
        }
        if to == anchor {
            in_range = false;
        }
        if item_visible_in_tree(registry, e) {
            if in_range || edge {
                if !is_cell_selected(registry, e, col) && cell_selectable(registry, e, col) {
                    select_cell_as(registry, t, &cfg, e, c, true, cause);
                    emit(
                        registry,
                        t,
                        "multi_selected",
                        cause,
                        Some(e),
                        [col as i64, 1],
                        [0.0; 2],
                    );
                }
            } else if is_cell_selected(registry, e, col) {
                deselect_as(registry, t, &cfg, e, c);
                emit(
                    registry,
                    t,
                    "multi_selected",
                    cause,
                    Some(e),
                    [col as i64, 0],
                    [0.0; 2],
                );
            }
        }
        at = next_in_tree(registry, e, false);
    }
    set_cursor(registry, t, Some(to), col);
    request_cursor_visible(registry, t);
}

/// `ui_page_down` / `ui_page_up`: the cursor moves up to ten shown rows.
fn page(registry: &mut Registry, t: Entity, cfg: &UiTree, down: bool, cause: u32) {
    let Some((it, col)) = tree_cursor(registry, t) else {
        return;
    };
    let step = |registry: &Registry, x: Entity| {
        if down {
            next_visible_item(registry, x, false)
        } else {
            prev_visible_item(registry, x, false)
        }
    };
    let mut to = it;
    for _ in 0..PAGE_ROWS {
        match step(registry, to) {
            Some(n) => to = n,
            None => break,
        }
    }
    if to == it {
        return;
    }
    if cfg.select_mode == TREE_SELECT_MULTI {
        set_cursor(registry, t, Some(to), col);
        emit(
            registry,
            t,
            "cell_selected",
            cause,
            Some(to),
            [col as i64, 0],
            [0.0; 2],
        );
    } else {
        let mut at = Some(to);
        while let Some(x) = at
            && !cell_selectable(registry, x, col)
        {
            at = step(registry, x);
        }
        let Some(x) = at else {
            return;
        };
        select_cell_as(registry, t, cfg, x, col.max(0) as usize, true, cause);
    }
    request_cursor_visible(registry, t);
}

/// Godot's `_do_incr_search`: the typed character extends the search text (a repeated single
/// character cycles), and the cursor moves to the next shown item with a selectable cell
/// whose text starts with it, ignoring case.
fn search(registry: &mut Registry, t: Entity, cfg: &UiTree, ch: char, cause: u32) {
    let tm = now(registry);
    let s = state(registry, t);
    let id = registry.register_blob(SEARCH_BLOB);
    let mut text = String::from_utf8_lossy(registry.blob(t, id).unwrap_or_default()).into_owned();
    let add = ch.to_string();
    if tm - s.search_time > SEARCH_INTERVAL {
        text = add;
    } else if text != add {
        text.push(ch);
    }
    registry.set_blob(t, id, text.clone().into_bytes());
    put(
        registry,
        t,
        UiTreeState {
            search_time: tm,
            ..s
        },
    );
    let Some(from) = tree_cursor(registry, t)
        .map(|c| c.0)
        .or(tree_root(registry, t))
    else {
        return;
    };
    let find = text.to_lowercase();
    let n = columns(registry, t);
    let mut at = next_visible_item(registry, from, true);
    let mut guard = None;
    while let Some(x) = at {
        let texts = item_texts(registry, x);
        let cells = item_cells(registry, x);
        let hit =
            (0..n).find(|&c| texts[c].to_lowercase().starts_with(&find) && cells[c].selectable);
        if let Some(c) = hit {
            if cfg.select_mode == TREE_SELECT_MULTI {
                set_cursor(registry, t, Some(x), c as i32);
            } else {
                select_cell_as(registry, t, cfg, x, c, true, cause);
            }
            request_cursor_visible(registry, t);
            return;
        }
        at = next_visible_item(registry, x, true);
        if at == Some(from) {
            break;
        }
        match guard {
            None => guard = at,
            Some(g) if Some(g) == at => break,
            _ => {}
        }
    }
}

// ---- drawing ----

/// The node a tree label's text style comes from: its tree.
pub(crate) fn style_source(registry: &Registry, e: Entity) -> Option<Entity> {
    registry.get::<UiTreeText>(e)?;
    registry.get::<UiPart>(e)?.owner
}

/// The colour of a tree label's text.
pub(crate) fn text_color(registry: &Registry, e: Entity) -> Option<[f32; 4]> {
    registry.get::<UiTreeText>(e).map(|t| t.color)
}

fn focused(registry: &Registry, t: Entity) -> bool {
    registry
        .get::<UiState>(t)
        .is_some_and(|s| s.flags & STATE_FOCUS_VISIBLE != 0)
}

/// What tree `t` draws under its parts: its panel, the column title boxes, the scroll hints
/// and, while it shows the focus, its focus box.
fn tree_drawing(registry: &Registry, t: Entity, model: &Model, view: &View, v: Entity) -> DrawList {
    let mut d = DrawList::new();
    let size = view.size;
    if let Some(b) = style_box(registry, t, "panel") {
        d.style_box(b, [0.0, 0.0, size[0], size[1]]);
    }
    let s = state(registry, t);
    if model.cfg.column_titles_visible {
        let mut x = model.m.panel[0];
        for c in 0..model.cols.len() {
            let name = if s.pressed_title == c as i32 {
                "title_button_pressed"
            } else if s.hovered_title == c as i32 {
                "title_button_hover"
            } else {
                "title_button_normal"
            };
            let w = view.width(c);
            let r = view.mirror([x - view.offset[0], model.m.panel[1], w, model.title_h]);
            if let Some(b) = style_box(registry, t, name) {
                d.style_box(b, r);
            }
            x += w;
        }
    }
    if model.cfg.scroll_hint_mode != TREE_HINT_DISABLED
        && let Some(hint) = icon(registry, t, "scroll_hint")
    {
        let value = bar_value(registry, v) as f32;
        let below = value < model.content[1] - (view.content[3] - model.title_h) - 1.0;
        let hh = texture_size(registry, Some(hint))[1] as f32;
        let c = color(registry, t, "scroll_hint_color");
        let mode = model.cfg.scroll_hint_mode;
        let tile = model.cfg.tile_scroll_hint;
        if matches!(mode, TREE_HINT_BOTH | TREE_HINT_TOP) && value > 1.0 {
            d.texture_rect(hint, [0.0, 0.0, size[0], hh], tile, c, false);
        }
        if matches!(mode, TREE_HINT_BOTH | TREE_HINT_BOTTOM) && below {
            d.texture_rect(hint, [0.0, size[1] - hh, size[0], -hh], tile, c, false);
        }
    }
    if focused(registry, t)
        && let Some(b) = style_box(registry, t, "focus")
    {
        d.style_box(b, [0.0, 0.0, size[0], size[1]]);
    }
    d
}

/// What the content part of tree `t` draws, in its own space: per shown row Godot's
/// `draw_item` boxes, guides, backgrounds, check boxes, range arrows, icons, buttons, the
/// cursor and the fold arrow.
fn content_drawing(registry: &Registry, t: Entity, model: &Model, view: &View) -> DrawList {
    let mut d = DrawList::new();
    let m = &model.m;
    let s = state(registry, t);
    let hover = Hover::shown(registry, model, &s);
    let focus = focused(registry, t);
    let clip = view.clip(model);
    let to_part = |r: [f32; 4]| [r[0] - clip[0], r[1] - clip[1], r[2], r[3]];
    let boxes = |name: &str| style_box(registry, t, name);
    let pick = |hovered: bool| match (hovered, focus) {
        (true, true) => boxes("hovered_selected_focus"),
        (true, false) => boxes("hovered_selected"),
        (false, true) => boxes("selected_focus"),
        (false, false) => boxes("selected"),
    };
    let guide = color(registry, t, "guide_color");
    let row_mode = model.cfg.select_mode == TREE_SELECT_ROW;
    let draw_x = view.draw_ofs(model)[0];
    for r in model.rows.iter().filter(|r| on_screen(model, view, r)) {
        let y = row_y(model, view, r);
        let mut row_rect_pending = row_mode;
        for cb in cell_boxes(model, view, r, y) {
            let c = cb.col;
            let cell = &r.cells[c];
            let cell_hovered = hover.cell(r.item, c);
            let button_hovered = cell_hovered && hover.button != -1;
            if row_rect_pending {
                row_rect_pending = false;
                let rr = [
                    view.content[0],
                    cb.item_rect[1],
                    view.content[2],
                    cb.item_rect[3],
                ];
                let rr = to_part(view.mirror(rr));
                if r.cells[0].selected {
                    if let Some(b) = pick(hover.row(r.item)) {
                        d.style_box(b, rr);
                    }
                } else if hover.row(r.item) {
                    let name = if button_hovered {
                        "hovered_dimmed"
                    } else {
                        "hovered"
                    };
                    if let Some(b) = boxes(name) {
                        d.style_box(b, rr);
                    }
                }
            }
            let cr = view.mirror(cb.cell_rect);
            if !row_mode {
                if cell_hovered && !cell.selected {
                    let name = if button_hovered {
                        "hovered_dimmed"
                    } else {
                        "hovered"
                    };
                    if let Some(b) = boxes(name) {
                        d.style_box(b, to_part(cr));
                    }
                }
                if cell.selected
                    && let Some(b) = pick(cell_hovered)
                {
                    d.style_box(b, to_part(cr));
                }
            }
            if m.guides {
                let p = to_part(cr);
                let bottom = p[1] + p[3];
                d.line([p[0], bottom], [p[0] + p[2], bottom], guide, 1.0, false);
            }
            if cell.custom_bg {
                let mut br = cb.cell_rect;
                if c == 0 {
                    br[0] = draw_x;
                    br[2] = cb.item_rect[2] + cb.ofs;
                }
                let br = to_part(view.mirror(br));
                let col = cell.bg_color;
                if cell.bg_outline {
                    for e in [
                        [br[0], br[1], br[2], 1.0],
                        [br[0], br[1] + br[3] - 1.0, br[2], 1.0],
                        [br[0], br[1], 1.0, br[3]],
                        [br[0] + br[2] - 1.0, br[1], 1.0, br[3]],
                    ] {
                        d.rect(e, col, true, -1.0, false);
                    }
                } else {
                    d.rect(br, col, true, -1.0, false);
                }
            }
            let ct = content(registry, t, model, view, r, &cb, &hover);
            if let (Some(art), Some(cr)) = (cell.custom_draw, ct.custom) {
                let blob = registry
                    .blob_id(DRAW_BLOB)
                    .and_then(|id| registry.blob(art, id));
                if let Some(bytes) = blob {
                    let at = to_part(cr);
                    d.append_moved(bytes, [at[0], at[1]]);
                }
            }
            if let Some((name, br)) = ct.button
                && let Some(b) = boxes(name)
            {
                d.style_box(b, to_part(br));
            }
            if let Some((tex, at)) = ct.mark {
                let s = texture_size(registry, Some(tex)).map(|v| v as f32);
                let mr = to_part([at[0], at[1], s[0], s[1]]);
                d.texture_rect(tex, mr, false, [1.0; 4], false);
            }
            if let (Some(tex), Some(ir)) = (cell.icon, ct.icon) {
                let full = icon_of(registry, cell);
                let mut region = match cell.icon_region {
                    [_, _, w, h] if w != 0.0 || h != 0.0 => cell.icon_region,
                    _ => [0.0, 0.0, full[0], full[1]],
                };
                let drawn = r.icons[c];
                if drawn[0] > ir[2] && drawn[0] > 0.0 {
                    region[2] = (region[2] * ir[2] / drawn[0]).trunc();
                }
                let m = cell.icon_modulate;
                d.texture_rect_region(tex, to_part(ir), region, m, false, false);
            }
            // The cell's buttons, from its end.
            let mut with = cb.with_buttons;
            for j in (0..r.buttons[c].len()).rev() {
                let bt = r.buttons[c][j];
                let ts = r.button_sizes[c][j];
                let bs = [ts[0] + m.button_min[0], ts[1] + m.button_min[1]];
                let bx = cb.ofs + with - bs[0] - view.offset[0] + draw_x;
                let pressed = s.pressed_item == Some(r.item)
                    && s.pressed_column == c as i32
                    && s.pressed_button == j as i32
                    && !bt.disabled;
                let hovered = hover.item == Some(r.item)
                    && hover.column == c as i32
                    && hover.button == j as i32
                    && !bt.disabled;
                if pressed || hovered {
                    let name = if pressed && hovered {
                        "button_pressed"
                    } else {
                        "button_hover"
                    };
                    let br = view.mirror([bx, y, bs[0], bs[1].max(r.h)]);
                    if let Some(b) = boxes(name) {
                        d.style_box(b, to_part(br));
                    }
                }
                if let Some(tex) = bt.texture {
                    let tx = bx + m.button_offset[0];
                    let ty = y + ((r.h - bs[1]) / 2.0).trunc() + m.button_offset[1];
                    let tr = view.mirror([tx, ty, ts[0], ts[1]]);
                    let col = if bt.disabled {
                        [1.0, 1.0, 1.0, 0.5]
                    } else {
                        bt.color
                    };
                    d.texture_rect(tex, to_part(tr), false, col, false);
                }
                with -= bs[0] + m.button_margin;
            }
            if model.cfg.select_mode == TREE_SELECT_MULTI
                && s.cursor == Some(r.item)
                && s.cursor_column == c as i32
            {
                let name = if focus { "cursor" } else { "cursor_unfocused" };
                if let Some(b) = boxes(name) {
                    d.style_box(b, to_part(cr));
                }
            }
        }
        if r.folds {
            let name = match (r.collapsed, view.rtl) {
                (false, _) => "arrow",
                (true, false) => "arrow_collapsed",
                (true, true) => "arrow_collapsed_mirrored",
            };
            if let Some(a) = icon(registry, t, name) {
                let full = texture_size(registry, Some(a)).map(|v| v as f32);
                let ax = r.x - view.offset[0] + draw_x + m.item_margin - full[0];
                let ay = y + ((r.h - full[1]) / 2.0).trunc();
                let mut w = full[0];
                let out = r.x + m.item_margin - view.width(0);
                if out > 0.0 {
                    w -= out;
                }
                if w > 0.0 {
                    let rect = to_part(view.mirror([ax, ay, w, full[1]]));
                    let src_x = if view.rtl { full[0] - w } else { 0.0 };
                    let src = [src_x, 0.0, w, full[1]];
                    d.texture_rect_region(a, rect, src, [1.0; 4], false, false);
                }
            }
        }
    }
    drop_indicator(registry, t, model, view, &mut d);
    d
}

/// After the last layout of a frame: writes every tree's drawing and its content part's.
pub(crate) fn paint(registry: &mut Registry) {
    let id = registry.register_blob(DRAW_BLOB);
    for (t, _) in all::<UiTree>(registry) {
        if registry.get::<UiNode>(t).is_none() {
            continue;
        }
        let Some((model, view, [v, _, content_part])) = snapshot(registry, t) else {
            continue;
        };
        for (e, list) in [
            (t, tree_drawing(registry, t, &model, &view, v)),
            (content_part, content_drawing(registry, t, &model, &view)),
        ] {
            let bytes = list.to_bytes();
            if registry.blob(e, id) != Some(&bytes[..]) {
                registry.set_blob(e, id, bytes);
            }
        }
    }
}
