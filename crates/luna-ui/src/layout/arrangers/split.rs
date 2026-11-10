//! `UiSplit`: panes in a row (a column when `vertical`) with a bar between each two, as
//! Godot's SplitContainer. Each bar sits at its default position plus its offset, clamped so
//! every pane keeps its minimum and maximum; the pointer behaviour lives in `widgets::split`.

use luna_ecs::{Entity, Registry, component};

use super::{Kid, Me};
use crate::style::{DATA_CONSTANT, DATA_ICON, has, value};
use crate::*;

/// `UiSplit::dragger_visibility` values: the grabber is drawn, hidden (the gap stays), or
/// hidden with no gap.
pub const DRAGGER_VISIBLE: u8 = 0;
pub const DRAGGER_HIDDEN: u8 = 1;
pub const DRAGGER_HIDDEN_COLLAPSED: u8 = 2;

/// Blob of a `UiSplit` node: each bar's offset from its default position, little-endian
/// `i32`s (Godot's `split_offsets`). No blob is one offset of 0.
pub const SPLIT_OFFSETS_BLOB: &str = "luna-ui::split_offsets";

component! {
    /// Lays the visible children out as panes along a row (a column when `vertical`), a bar
    /// of the theme's `separation` (at least the grabber icon) between each two. Bar `i` sits
    /// at its default position plus offset `i` of the `split_offsets` blob, clamped to the
    /// panes' minimum and maximum sizes; `collapsed` puts every bar at its default and stops
    /// dragging. `dragger_visibility` (`DRAGGER_*`) hides the grabber or the gap. The drag
    /// area of a bar is inset by the margins across the axis and shifted by `drag_area_offset`
    /// along it.
    pub struct UiSplit {
        pub drag_area_margin_begin: i32,
        pub drag_area_margin_end: i32,
        pub drag_area_offset: i32,
        pub vertical: bool,
        pub collapsed: bool,
        pub dragging_enabled: bool,
        pub dragger_visibility: u8,
    }
}

impl Default for UiSplit {
    fn default() -> Self {
        UiSplit {
            drag_area_margin_begin: 0,
            drag_area_margin_end: 0,
            drag_area_offset: 0,
            vertical: false,
            collapsed: false,
            dragging_enabled: true,
            dragger_visibility: DRAGGER_VISIBLE,
        }
    }
}

/// The offsets in a `split_offsets` blob.
pub(crate) fn decode(bytes: Option<&[u8]>) -> Vec<i32> {
    match bytes {
        None => vec![0],
        Some(b) => b
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| i32::from_le_bytes(*c))
            .collect(),
    }
}

pub(crate) fn encode(offsets: &[i32]) -> Vec<u8> {
    offsets.iter().flat_map(|o| o.to_le_bytes()).collect()
}

/// A split with its resolved theme items and its offsets.
#[derive(Clone, Debug, PartialEq)]
pub struct Split {
    pub split: UiSplit,
    /// The gap between two panes.
    pub sep: i32,
    /// The theme's `minimum_grab_thickness`: the least thickness of a bar's drag area.
    pub grab: i32,
    pub offsets: Vec<i32>,
}

/// One pane along the split's axis.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pane {
    /// Bound minimum and combined maximum (-1: none), unrounded.
    pub min: f32,
    pub max: f32,
    /// The stretch ratio when the pane expands, else 0.
    pub ratio: f32,
}

impl Pane {
    fn expands(&self) -> bool {
        self.ratio > 0.0
    }
}

/// Godot's `CLAMP`: below `lo` gives `lo` even when `lo > hi`.
fn clamp<T: PartialOrd>(x: T, lo: T, hi: T) -> T {
    if x < lo {
        lo
    } else if x > hi {
        hi
    } else {
        x
    }
}

const CMP_EPSILON: f32 = 0.00001;

fn is_zero_approx(a: f32) -> bool {
    a.abs() < CMP_EPSILON
}

fn is_equal_approx(a: f32, b: f32) -> bool {
    a == b || (a - b).abs() < (CMP_EPSILON * a.abs()).max(CMP_EPSILON)
}

/// The grabber icon of split `e`: the theme's `grabber` where its type has one (the fixed
/// horizontal and vertical splits), else `h_grabber` or `v_grabber`.
pub(crate) fn grabber(registry: &Registry, e: Entity, vertical: bool) -> Option<Entity> {
    let name = if has(registry, e, DATA_ICON, "grabber", "") {
        "grabber"
    } else if vertical {
        "v_grabber"
    } else {
        "h_grabber"
    };
    value(registry, e, DATA_ICON, name).entity()
}

pub(crate) fn texture_size(registry: &Registry, t: Option<Entity>) -> [i32; 2] {
    t.and_then(|t| registry.get::<draw::UiTexture>(t))
        .map_or([0; 2], |t| [t.width as i32, t.height as i32])
}

impl Split {
    pub fn of(registry: &Registry, e: Entity, s: &UiSplit) -> Split {
        let constant = |n| value(registry, e, DATA_CONSTANT, n).int();
        let sep = if s.dragger_visibility == DRAGGER_HIDDEN_COLLAPSED {
            0
        } else {
            let icon = texture_size(registry, grabber(registry, e, s.vertical));
            constant("separation").max(icon[s.vertical as usize])
        };
        let id = registry.blob_id(SPLIT_OFFSETS_BLOB);
        Split {
            split: *s,
            sep,
            grab: constant("minimum_grab_thickness"),
            offsets: decode(id.and_then(|id| registry.blob(e, id))),
        }
    }

    pub fn axis(&self) -> usize {
        self.split.vertical as usize
    }

    pub(crate) fn panes(&self, kids: &[Kid]) -> Vec<Pane> {
        let a = self.axis();
        kids.iter()
            .map(|k| {
                let expands =
                    k.place.size_flags[a] & SIZE_EXPAND != 0 && k.place.stretch_ratio > 0.0;
                Pane {
                    min: k.bound_min()[a],
                    max: k.measure.max[a],
                    ratio: if expands { k.place.stretch_ratio } else { 0.0 },
                }
            })
            .collect()
    }

    /// Main axis: the panes' truncated minimums and the gaps; cross axis: the largest.
    pub fn measure(&self, kids: &[Kid]) -> ([f32; 2], [f32; 2]) {
        let (main, cross) = (self.axis(), 1 - self.axis());
        let sum = |size: &dyn Fn(&Kid) -> [f32; 2]| {
            let mut out = [0i32; 2];
            if kids.len() >= 2 {
                out[main] = self.sep * (kids.len() as i32 - 1);
            }
            for k in kids {
                let s = size(k);
                out[main] += s[main] as i32;
                out[cross] = (out[cross] as f32).max(s[cross]) as i32;
            }
            out.map(|v| v as f32)
        };
        (sum(&|k| k.bound_min()), sum(&|k| k.measure.desired))
    }

    /// Godot's default bar positions at length `len`: expanding panes share the free space by
    /// stretch ratio (truncated, with an error accumulator); a bar before every expanding pane
    /// hugs the start, one after all of them the end.
    pub(crate) fn defaults(&self, len: i32, panes: &[Pane]) -> Vec<i32> {
        let n = panes.len();
        if n <= 1 {
            return vec![];
        }
        let sep = self.sep;
        let mut stretchable = (len - sep * (n as i32 - 1)) as f32;
        let (mut total, mut expand_count) = (0.0f32, 0);
        let mut size: Vec<i32> = panes.iter().map(|p| p.min as i32).collect();
        let mut stretch: Vec<bool> = panes.iter().map(Pane::expands).collect();
        for (p, s) in panes.iter().zip(&size) {
            if p.expands() {
                total += p.ratio;
                expand_count += 1;
            } else {
                stretchable -= *s as f32;
            }
        }
        if expand_count == 2 && n == 2 {
            // Godot's two-expanding-panes case ignores the minimums.
            let ratio = panes[0].ratio / (panes[0].ratio + panes[1].ratio);
            return vec![((len as f32 * ratio) as f64 - sep as f64 * 0.5) as i32];
        }
        while total > 0.0 && stretchable > 0.0 {
            let mut refit = true;
            let mut error = 0.0f32;
            for (i, p) in panes.iter().enumerate() {
                if !stretch[i] {
                    continue;
                }
                let (min, max) = (p.min as i32, p.max as i32);
                let want = p.ratio / total * stretchable;
                error += want - (want as i32) as f32;
                if want < min as f32 {
                    total -= p.ratio;
                    stretchable -= min as f32;
                    (stretch[i], size[i], refit) = (false, min, false);
                    break;
                } else if max >= 0 && want > max as f32 {
                    total -= p.ratio;
                    stretchable -= max as f32;
                    (stretch[i], size[i], refit) = (false, max, false);
                    break;
                }
                size[i] = want as i32;
                if error >= 1.0 {
                    size[i] += 1;
                    error -= 1.0;
                }
            }
            if refit {
                break;
            }
        }
        let (mut pos, mut seen) = (0, 0);
        (0..n - 1)
            .map(|i| {
                pos += size[i];
                seen += panes[i].expands() as i32;
                let at = if seen == 0 {
                    0
                } else if seen >= expand_count {
                    len - sep
                } else {
                    pos
                };
                pos += sep;
                at
            })
            .collect()
    }

    /// The positions bar `i` may take so that the panes keep their minimums and maximums.
    fn range(&self, i: usize, len: i32, panes: &[Pane]) -> (i32, i32) {
        let (sep, bars) = (self.sep, panes.len() as i32 - 1);
        let i32_ = i as i32;
        let (mut lo, mut hi) = (sep * i32_, len - sep * (bars - i32_));
        let (mut max_left, mut max_right) = (sep * i32_, sep * (bars - i32_));
        let (mut has_left, mut has_right) = (true, true);
        for (j, p) in panes.iter().enumerate() {
            let max = p.max as i32;
            if j <= i {
                lo += p.min as i32;
                if has_left {
                    if max >= 0 {
                        max_left += max;
                    } else {
                        has_left = false;
                    }
                }
            } else {
                hi -= p.min as i32;
                if has_right {
                    if max >= 0 {
                        max_right += max;
                    } else {
                        has_right = false;
                    }
                }
            }
        }
        if has_left {
            hi = hi.min(max_left);
        }
        if has_right {
            lo = lo.max(len - max_right);
        }
        (lo, hi)
    }

    /// Godot's bar positions at length `len` from the defaults and `offsets` (grown to one per
    /// bar). Without `priority` an earlier bar pushes later ones; with it that bar keeps its
    /// place, pushes the others both ways and every offset is rewritten to what was reached.
    /// Positions are mirrored for a row under RTL.
    pub(crate) fn positions(
        &self,
        len: i32,
        panes: &[Pane],
        defaults: &[i32],
        offsets: &mut Vec<i32>,
        priority: Option<usize>,
        rtl: bool,
    ) -> Vec<i32> {
        let (sep, bars) = (self.sep, defaults.len());
        if offsets.len() < bars || offsets.is_empty() {
            offsets.resize(bars.max(1), 0);
        }
        let mirror = rtl && !self.split.vertical;
        let flip = |p: Vec<i32>| -> Vec<i32> {
            if mirror {
                p.into_iter().map(|x| len - x - sep).collect()
            } else {
                p
            }
        };
        if self.split.collapsed {
            let pos: Vec<i32> = (0..bars)
                .map(|i| {
                    let (lo, hi) = self.range(i, len, panes);
                    clamp(defaults[i], lo, hi)
                })
                .collect();
            if priority.is_some() {
                for i in 0..bars {
                    offsets[i] = pos[i] - defaults[i];
                }
            }
            return flip(pos);
        }
        let mut pos: Vec<i32> = (0..bars)
            .map(|i| {
                let (lo, hi) = self.range(i, len, panes);
                clamp(defaults[i] + offsets[i], lo, hi)
            })
            .collect();
        match priority {
            None => {
                for i in 0..bars.saturating_sub(1) {
                    let push = pos[i] + sep + panes[i + 1].min as i32;
                    if pos[i + 1] < push {
                        pos[i + 1] = push;
                        let (lo, hi) = self.range(i, len, panes);
                        pos[i] = clamp(pos[i], lo, hi);
                    }
                }
            }
            Some(k) => {
                let at = pos[k];
                for i in (0..k).rev() {
                    let right = if i + 1 == k { at } else { pos[i + 1] };
                    let p = &panes[i + 1];
                    pos[i] = pos[i].min(right - sep - p.min as i32);
                    if p.max as i32 >= 0 {
                        pos[i] = pos[i].max(right - sep - p.max as i32);
                    }
                }
                for i in k + 1..bars {
                    let left = if i == k + 1 { at } else { pos[i - 1] };
                    let p = &panes[i];
                    pos[i] = pos[i].max(left + sep + p.min as i32);
                    if p.max as i32 >= 0 {
                        pos[i] = pos[i].min(left + sep + p.max as i32);
                    }
                }
                for i in 0..bars {
                    offsets[i] = pos[i] - defaults[i];
                }
            }
        }
        flip(pos)
    }

    /// The bar positions of the panes `kids` in a node of `size`, as laid out.
    pub(crate) fn bar_positions(&self, size: [f32; 2], kids: &[Kid], rtl: bool) -> Vec<i32> {
        let len = size[self.axis()] as i32;
        let panes = self.panes(kids);
        let defaults = self.defaults(len, &panes);
        self.positions(len, &panes, &defaults, &mut self.offsets.clone(), None, rtl)
    }

    /// Each pane's slot: between its bars, across the whole node.
    pub fn slots(&self, size: [f32; 2], me: &Me, kids: &[Kid]) -> Vec<UiRect> {
        let whole = size.map(|v| v as i32 as f32);
        if kids.len() < 2 {
            let r = UiRect {
                position: [0.0; 2],
                size,
            };
            return vec![r; kids.len()];
        }
        let a = self.axis();
        let pos = self.bar_positions(size, kids, me.rtl);
        let (sep, last, len) = (self.sep, pos.len(), whole[a] as i32);
        (0..kids.len())
            .map(|i| {
                let (start, end) = if !self.split.vertical && me.rtl {
                    (
                        if i >= last { 0 } else { pos[i] + sep },
                        if i == 0 { len } else { pos[i - 1] },
                    )
                } else {
                    (
                        if i == 0 { 0 } else { pos[i - 1] + sep },
                        if i >= last { len } else { pos[i] },
                    )
                };
                let mut r = UiRect {
                    position: [0.0; 2],
                    size: whole,
                };
                r.position[a] = start as f32;
                r.size[a] = (end - start) as f32;
                r
            })
            .collect()
    }

    /// The thickness of a bar's drag area and how far it reaches before the bar.
    fn drag_thickness(&self) -> (i32, f32) {
        let ctrl = self.sep.max(self.grab);
        (ctrl, (ctrl - self.sep) as f32 * 0.5)
    }

    /// Each bar's drag area in a node of `size` (empty with fewer than two panes).
    pub fn bars(&self, size: [f32; 2], rtl: bool, kids: &[Kid]) -> Vec<UiRect> {
        if kids.len() < 2 {
            return vec![];
        }
        let s = &self.split;
        let whole = size.map(|v| v as i32);
        let (ctrl, before) = self.drag_thickness();
        let (mb, me) = (s.drag_area_margin_begin, s.drag_area_margin_end);
        let shift = s.drag_area_offset as f32;
        self.bar_positions(size, kids, rtl)
            .into_iter()
            .map(|p| {
                let along = p as f32 - before;
                if s.vertical {
                    UiRect {
                        position: [(if rtl { me } else { mb }) as f32, along + shift],
                        size: [(whole[0] - mb - me) as f32, ctrl as f32],
                    }
                } else {
                    let shift = if rtl { -shift } else { shift };
                    UiRect {
                        position: [along + shift, mb as f32],
                        size: [ctrl as f32, (whole[1] - mb - me) as f32],
                    }
                }
            })
            .collect()
    }

    /// The bar inside a drag area of `size`: x, y, width, height.
    pub(crate) fn bar_in_area(&self, size: [f32; 2], rtl: bool) -> [f32; 4] {
        let (_, before) = self.drag_thickness();
        let off = self.split.drag_area_offset;
        let sep = self.sep as f32;
        if self.split.vertical {
            [0.0, (before as i32 - off) as f32, size[0], sep]
        } else {
            let off = if rtl { -off } else { off };
            [(before as i32 - off) as f32, 0.0, sep, size[1]]
        }
    }

    /// Each pane's size along the axis that `offsets` ask for (Godot's desired sizes).
    pub(crate) fn wanted_sizes(&self, len: i32, defaults: &[i32], offsets: &[i32]) -> Vec<i32> {
        let mut out = Vec::with_capacity(defaults.len() + 1);
        let mut start = 0;
        for (d, o) in defaults.iter().zip(offsets) {
            let end = d + o;
            out.push(end - start);
            start = end + self.sep;
        }
        out.push(len - start);
        out
    }

    /// Offsets that give the panes the sizes they `want` (Godot's `_set_desired_sizes`): free
    /// space grows the expanding panes by ratio, a lack shrinks them by ratio, then shrinks the
    /// largest other panes first, `priority` last. `max` is the maximum the node propagates.
    pub(crate) fn offsets_for(
        &self,
        len: f32,
        panes: &[Pane],
        want: &[i32],
        priority: Option<usize>,
        max: Option<f32>,
        defaults: &[i32],
    ) -> Vec<i32> {
        struct Data {
            min: f32,
            max: f32,
            ratio: f32,
            size: f32,
            priority: bool,
        }
        let sep = self.sep;
        let mut total = sep as f32 * (want.len() as f32 - 1.0);
        let mut stretch_total = 0.0;
        let mut data: Vec<Data> = panes
            .iter()
            .zip(want)
            .enumerate()
            .map(|(i, (p, &w))| {
                let size = p.min.max(w as f32);
                total += size;
                // The priority pane does not shrink with the expanding ones.
                let ratio = if Some(i) == priority { 0.0 } else { p.ratio };
                stretch_total += ratio;
                Data {
                    min: p.min,
                    max: p.max,
                    ratio,
                    size,
                    priority: Some(i) == priority,
                }
            })
            .collect();
        let stretch_max = match max {
            Some(m) if stretch_total > 0.0 => m,
            _ => len,
        };
        let mut avail = stretch_max - total;
        let capped = |d: &Data| d.max >= 0.0 && d.size >= d.max;
        while avail > 0.0 {
            let growable: f32 = data
                .iter()
                .filter(|d| d.ratio > 0.0 && !capped(d))
                .map(|d| d.ratio)
                .sum();
            if growable <= 0.0 {
                break;
            }
            let grow = avail / growable;
            let before = avail;
            for d in data.iter_mut().filter(|d| d.ratio > 0.0) {
                if capped(d) {
                    continue;
                }
                let prev = d.size;
                let target = prev + grow * d.ratio;
                d.size = if d.max >= 0.0 {
                    target.min(d.max)
                } else {
                    target
                };
                avail -= d.size - prev;
            }
            if is_zero_approx(avail) || is_equal_approx(avail, before) {
                break;
            }
        }
        while avail < 0.0 {
            let shrinkable = data.iter().filter(|d| d.ratio > 0.0 && d.size > d.min);
            let (ratio, amount) =
                shrinkable.fold((0.0, 0.0), |(r, a), d| (r + d.ratio, a + d.size - d.min));
            if ratio == 0.0 {
                break;
            }
            let shrink = (-avail).min(amount) / ratio;
            if is_zero_approx(shrink) {
                break;
            }
            let before = avail;
            for d in data.iter_mut().filter(|d| d.ratio > 0.0 && d.size > d.min) {
                let prev = d.size;
                d.size = clamp(prev - shrink * d.ratio, d.min, d.size);
                avail += prev - d.size;
            }
            if is_equal_approx(avail, before) {
                break;
            }
        }
        // The largest panes shrink first, toward the second largest.
        let mut skip_priority = true;
        while avail < 0.0 {
            let (mut largest, mut target, mut count) = (0.0f32, 0.0f32, 0);
            let open = |d: &Data, skip: bool| !(d.size <= d.min || skip && d.priority);
            for d in data.iter().filter(|d| open(d, skip_priority)) {
                if d.size > largest {
                    (target, largest, count) = (largest, d.size, 1);
                } else if d.size == largest {
                    count += 1;
                } else if d.size > target {
                    target = d.size;
                }
            }
            if largest <= 0.0 {
                if skip_priority {
                    skip_priority = false;
                    continue;
                }
                break;
            }
            let target = target.max(largest + avail / count as f32);
            let before = avail;
            for d in data.iter_mut() {
                if open(d, skip_priority) && d.size == largest {
                    d.size = clamp(target, d.min, d.size);
                    avail += largest - d.size;
                }
            }
            if is_zero_approx(avail) || is_equal_approx(avail, before) {
                break;
            }
        }
        let mut offsets = Vec::with_capacity(defaults.len().max(1));
        let (mut pos, mut error) = (0, 0.0f32);
        for (d, &default) in data.iter().zip(defaults) {
            let mut size = d.size as i32;
            // Godot's carry only runs for whole sizes, where it adds nothing.
            if size as f32 == d.size {
                error += d.size - size as f32;
                if error > 1.0 {
                    error -= 1.0;
                    size += 1;
                }
            }
            pos += size;
            offsets.push(pos - default);
            pos += sep;
        }
        offsets.resize(defaults.len().max(1), 0);
        offsets
    }
}
