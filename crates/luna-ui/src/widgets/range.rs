//! Value widgets: the value model `UiRange` (Godot's Range) and the kinds built on it, sliders
//! (`slider`), scroll bars (`scroll_bar`), progress bars and texture progress bars
//! (`progress`).
//!
//! The setters here emit what Godot's do; raw writes of `UiRange` emit nothing and are clamped
//! before the next layout. Ranges share a value by pointing `share` at another range: the group
//! holds one model, mirrored into every member's component.

mod progress;
mod scroll_bar;
mod slider;

use luna_ecs::{Entity, Registry, component};
use luna_platform_module::{INPUT_CAUSE_AGENT, InputEvent};

use crate::layout::MeasureFn;
use crate::style::{DATA_ICON, DATA_STYLEBOX, StyleBox, value};
use crate::*;

pub use progress::{
    FILL_BEGIN_TO_END, FILL_BILINEAR_LEFT_AND_RIGHT, FILL_BILINEAR_TOP_AND_BOTTOM,
    FILL_BOTTOM_TO_TOP, FILL_CLOCKWISE, FILL_CLOCKWISE_AND_COUNTER_CLOCKWISE,
    FILL_COUNTER_CLOCKWISE, FILL_END_TO_BEGIN, FILL_LEFT_TO_RIGHT, FILL_RIGHT_TO_LEFT,
    FILL_TOP_TO_BOTTOM, PERCENTAGE_PART, UiProgress, UiTextureProgress, radial, set_fill_degrees,
    set_radial_initial_angle,
};
pub use scroll_bar::UiScrollBar;
pub(crate) use scroll_bar::{scroll, scroll_to};
pub use slider::{
    TICK_POSITION_BOTH, TICK_POSITION_BOTTOM_RIGHT, TICK_POSITION_CENTER, TICK_POSITION_TOP_LEFT,
    UiSlider,
};

component! {
    /// A value between `min` and `max` (Godot's Range). Setting the value snaps it to whole
    /// `step`s from `min` (when `step` > 0, in decimal), rounds it when `rounded`, then clamps
    /// it to `max - page` and to `min` unless `allow_greater` / `allow_lesser`. A range whose
    /// `share` names another range joins that range's group: one model (every field but `share`
    /// and `rounded`) that `luna.ui` mirrors into each member.
    pub struct UiRange {
        pub share: Option<Entity>,
        pub min: f64,
        pub max: f64,
        pub step: f64,
        pub page: f64,
        pub value: f64,
        pub exp_ratio: bool,
        pub rounded: bool,
        pub allow_greater: bool,
        pub allow_lesser: bool,
    }
}

impl Default for UiRange {
    fn default() -> Self {
        UiRange {
            share: None,
            min: 0.0,
            max: 100.0,
            step: 1.0,
            page: 0.0,
            value: 0.0,
            exp_ratio: false,
            rounded: false,
            allow_greater: false,
            allow_lesser: false,
        }
    }
}

/// Godot's `CLAMP`, which never panics on an empty interval.
fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

/// Godot's `is_equal_approx`.
pub(crate) fn approx(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() < (1e-5 * a.abs()).max(1e-5)
}

/// Godot's `String::num`: `x` rounded to 14 significant digits, as decimal digits and the
/// number of decimals.
fn decimal(x: f64) -> (i128, u32) {
    let mut d = 14;
    if x.abs() > 10.0 {
        d -= x.abs().log10().floor() as i32;
    }
    let d = if d < 0 { 6 } else { d.min(32) } as u32;
    let s = format!("{x:.0$}", d as usize);
    (s.replace('.', "").parse().unwrap_or(0), d)
}

/// `v` to the nearest multiple of `step` (halves up), in decimal as Godot's `_snapped_r128`,
/// so 0.1 + 0.2 snapped to 0.1 is 0.3.
fn snap(v: f64, step: f64) -> f64 {
    if step == 0.0 || v.is_nan() {
        return v;
    }
    if v.abs() > 1e18 * step.abs() {
        return (v / step + 0.5).floor() * step;
    }
    let decimals = 18.min(14 - v.abs().max(step).log10().floor() as i32);
    let scale = 10f64.powi(decimals);
    let ((vd, dv), (sd, ds)) = (decimal(v * scale), decimal(step * scale));
    if sd == 0 {
        return v;
    }
    // floor(v / s + 1/2) with v = vd / 10^dv and s = sd / 10^ds, exactly.
    let (pv, ps) = (10i128.pow(dv), 10i128.pow(ds));
    let (num, den) = (2 * vd * ps + sd * pv, 2 * sd * pv);
    let q = if den > 0 {
        num.div_euclid(den)
    } else {
        (-num).div_euclid(-den)
    };
    format!("{}e{}", q * sd, -(ds as i32 + decimals))
        .parse()
        .unwrap_or(v)
}

impl UiRange {
    /// `v` snapped to the steps from `min` (Godot's first step of setting a value).
    pub fn snapped(&self, v: f64) -> f64 {
        if self.step <= 0.0 {
            v
        } else if self.min.abs() > self.step * 1e14 {
            snap(v, self.step)
        } else {
            snap(v - self.min, self.step) + self.min
        }
    }

    /// The value setting `v` stores (Godot's `_calc_value`): snapped, rounded, clamped; NaN
    /// stays.
    pub fn clamped(&self, v: f64) -> f64 {
        if v.is_nan() {
            return v;
        }
        let mut v = self.snapped(v);
        if self.rounded {
            v = v.round();
        }
        if !self.allow_greater && v > self.max - self.page {
            v = self.max - self.page;
        }
        if !self.allow_lesser && v < self.min {
            v = self.min;
        }
        v
    }

    fn exp(&self) -> Option<(f64, f64)> {
        let log2 = |v: f64| v.ln() / 2f64.ln();
        (self.exp_ratio && self.min >= 0.0).then(|| {
            let lo = if self.min == 0.0 { 0.0 } else { log2(self.min) };
            (lo, log2(self.max))
        })
    }

    /// Where the value lies between `min` (0) and `max` (1), on a log scale with `exp_ratio`
    /// and `min` ≥ 0; an empty range is 1.
    pub fn ratio(&self) -> f64 {
        if approx(self.max, self.min) {
            return 1.0;
        }
        let v = clamp(self.value, self.min, self.max);
        match self.exp() {
            Some((lo, hi)) => clamp((v.ln() / 2f64.ln() - lo) / (hi - lo), 0.0, 1.0),
            None => clamp((v - self.min) / (self.max - self.min), 0.0, 1.0),
        }
    }

    /// The value Godot's `set_as_ratio(r)` sets before clamping it: whole steps from `min`
    /// (or the log scale), within `min` and `max`.
    pub fn value_at_ratio(&self, r: f64) -> f64 {
        let v = match self.exp() {
            Some((lo, hi)) => 2f64.powf(lo + (hi - lo) * r),
            None => {
                let percent = (self.max - self.min) * r;
                if self.step > 0.0 {
                    (percent / self.step).round() * self.step + self.min
                } else {
                    percent + self.min
                }
            }
        };
        clamp(v, self.min, self.max)
    }

    /// The model normalised as Godot's setters keep it: `max` ≥ `min`, the page within the
    /// range and the value clamped.
    fn normalized(&self) -> UiRange {
        let max = self.max.max(self.min);
        let r = UiRange {
            max,
            page: clamp(self.page, 0.0, max - self.min),
            ..*self
        };
        UiRange {
            value: r.clamped(r.value),
            ..r
        }
    }

    /// Whether both hold the same bits (NaN equals NaN).
    fn same(&self, o: &UiRange) -> bool {
        let f = |r: &UiRange| [r.min, r.max, r.step, r.page, r.value].map(f64::to_bits);
        let b = |r: &UiRange| [r.exp_ratio, r.rounded, r.allow_greater, r.allow_lesser];
        self.share == o.share && f(self) == f(o) && b(self) == b(o)
    }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiRange>();
    slider::register(registry);
    scroll_bar::register(registry);
    progress::register(registry);
}

/// Defines the value kinds when they are missing.
pub(crate) fn define_kinds(registry: &mut Registry) {
    slider::define_kinds(registry);
    scroll_bar::define_kinds(registry);
    progress::define_kinds(registry);
}

/// The range whose model `e` mirrors: the end of its `share` links.
fn head(registry: &Registry, e: Entity) -> Entity {
    let mut h = e;
    for _ in 0..16 {
        match registry.get::<UiRange>(h).and_then(|r| r.share) {
            Some(s) if s != e && s != h && registry.get::<UiRange>(s).is_some() => h = s,
            _ => break,
        }
    }
    h
}

/// `e`, then every other range sharing its model.
fn group(registry: &mut Registry, e: Entity) -> Vec<Entity> {
    let h = head(registry, e);
    let mut out = vec![e];
    for (x, _) in all::<UiRange>(registry) {
        if x != e && head(registry, x) == h {
            out.push(x);
        }
    }
    out
}

/// The model `e` sees: its group's, with its own `share` and `rounded`.
fn model(registry: &Registry, e: Entity) -> Result<UiRange, String> {
    let own = registry
        .get::<UiRange>(e)
        .ok_or_else(|| format!("entity {} has no value range", e.to_bits()))?;
    let h = registry.get::<UiRange>(head(registry, e)).unwrap_or(own);
    Ok(UiRange {
        share: own.share,
        rounded: own.rounded,
        ..*h
    })
}

/// Writes `m` into every range of `e`'s group, each keeping its `share` and `rounded`.
fn write(registry: &mut Registry, e: Entity, m: UiRange) {
    for x in group(registry, e) {
        let cur = *registry.get::<UiRange>(x).unwrap();
        let new = UiRange {
            share: cur.share,
            rounded: cur.rounded,
            ..m
        };
        if !new.same(&cur) {
            registry.insert(x, (new,));
        }
    }
}

/// Emits `kind` (`value_changed` with `f0` the value) from every node of `e`'s group, `e` first.
fn notify(registry: &mut Registry, e: Entity, kind: &str, cause: u32) {
    for x in group(registry, e) {
        if registry.get::<UiNode>(x).is_none() {
            continue;
        }
        let mut ev = events::event(registry, kind, cause, x);
        if kind == "value_changed" {
            ev.f[0] = registry.get::<UiRange>(x).map_or(0.0, |r| r.value);
        }
        events::emit(registry, ev, &[]);
        if kind == "value_changed" {
            super::graph::value_changed(registry, x, cause);
        }
    }
}

/// Sets `e`'s value; with a `cause`, a change emits `value_changed` from each range of its
/// group. Returns whether the value changed.
pub(crate) fn set(
    registry: &mut Registry,
    e: Entity,
    v: f64,
    cause: Option<u32>,
) -> Result<bool, String> {
    let r = model(registry, e)?;
    let new = r.clamped(v);
    if new.to_bits() != r.value.to_bits() {
        write(registry, e, UiRange { value: new, ..r });
    }
    let changed = new != r.value && !(new.is_nan() && r.value.is_nan());
    if changed && let Some(cause) = cause {
        notify(registry, e, "value_changed", cause);
    }
    Ok(changed)
}

/// Sets the value of range `e` (and of the ranges sharing it); a change emits `value_changed`
/// (`f0` the value) from each of them.
pub fn set_value(registry: &mut Registry, e: Entity, v: f64) -> Result<(), String> {
    set(registry, e, v, Some(events::CAUSE_API)).map(|_| ())
}

/// Sets the value of range `e` without events (Godot's `set_value_no_signal`).
pub fn set_value_silent(registry: &mut Registry, e: Entity, v: f64) -> Result<(), String> {
    set(registry, e, v, None).map(|_| ())
}

/// Sets the value of range `e` from a ratio (Godot's `set_as_ratio`).
pub fn set_ratio(registry: &mut Registry, e: Entity, r: f64) -> Result<(), String> {
    let v = model(registry, e)?.value_at_ratio(r);
    set_value(registry, e, v)
}

/// Applies `edit` to `e`'s model; when the model changed, sets the value again (when
/// `revalue`) and emits `changed`.
fn configure(
    registry: &mut Registry,
    e: Entity,
    revalue: bool,
    edit: impl FnOnce(&mut UiRange),
) -> Result<(), String> {
    let r = model(registry, e)?;
    let mut m = r;
    edit(&mut m);
    if m.same(&r) {
        return Ok(());
    }
    write(registry, e, m);
    if revalue {
        set(registry, e, m.value, Some(events::CAUSE_API))?;
    }
    notify(registry, e, "changed", events::CAUSE_API);
    Ok(())
}

/// Sets the minimum of range `e` (the maximum and page follow); emits `value_changed` when the
/// value moved, then `changed`.
pub fn set_min(registry: &mut Registry, e: Entity, min: f64) -> Result<(), String> {
    configure(registry, e, true, |r| {
        r.min = min;
        r.max = r.max.max(min);
        r.page = clamp(r.page, 0.0, r.max - r.min);
    })
}

/// Sets the maximum of range `e` (at least its minimum; the page follows); emits
/// `value_changed` when the value moved, then `changed`.
pub fn set_max(registry: &mut Registry, e: Entity, max: f64) -> Result<(), String> {
    configure(registry, e, true, |r| {
        r.max = max.max(r.min);
        r.page = clamp(r.page, 0.0, r.max - r.min);
    })
}

/// Sets the step of range `e` (the value is not snapped again); emits `changed`.
pub fn set_step(registry: &mut Registry, e: Entity, step: f64) -> Result<(), String> {
    configure(registry, e, false, |r| r.step = step)
}

/// Sets the page of range `e` (within the range); emits `value_changed` when the value moved,
/// then `changed`.
pub fn set_page(registry: &mut Registry, e: Entity, page: f64) -> Result<(), String> {
    configure(registry, e, true, |r| {
        r.page = clamp(page, 0.0, r.max - r.min)
    })
}

/// Takes `e` out of its group: ranges that followed `e` follow the next one instead.
fn leave(registry: &mut Registry, e: Entity) {
    let own = *registry.get::<UiRange>(e).unwrap();
    let followers: Vec<Entity> = all::<UiRange>(registry)
        .into_iter()
        .filter(|(x, r)| *x != e && r.share == Some(e))
        .map(|(x, _)| x)
        .collect();
    let next = own
        .share
        .filter(|_| head(registry, e) != e)
        .or(followers.first().copied());
    for f in followers {
        registry.get_mut::<UiRange>(f).unwrap().share = Some(next.unwrap()).filter(|&n| n != f);
    }
    registry.get_mut::<UiRange>(e).unwrap().share = None;
}

/// Range `e` joins the group of range `with` (Godot's `share`): it takes the group's model and
/// emits `changed` then `value_changed`, whatever changed.
pub fn share(registry: &mut Registry, e: Entity, with: Entity) -> Result<(), String> {
    model(registry, with)?;
    model(registry, e)?;
    if head(registry, with) != head(registry, e) {
        leave(registry, e);
        let h = head(registry, with);
        let m = *registry.get::<UiRange>(h).unwrap();
        let own = *registry.get::<UiRange>(e).unwrap();
        registry.insert(
            e,
            (UiRange {
                share: Some(h),
                rounded: own.rounded,
                ..m
            },),
        );
    }
    for kind in ["changed", "value_changed"] {
        if registry.get::<UiNode>(e).is_some() {
            let mut ev = events::event(registry, kind, events::CAUSE_API, e);
            if kind == "value_changed" {
                ev.f[0] = registry.get::<UiRange>(e).unwrap().value;
            }
            events::emit(registry, ev, &[]);
        }
    }
    Ok(())
}

/// Range `e` leaves its group with a copy of the model (Godot's `unshare`); emits nothing.
pub fn unshare(registry: &mut Registry, e: Entity) -> Result<(), String> {
    let m = model(registry, e)?;
    leave(registry, e);
    registry.insert(e, (UiRange { share: None, ..m },));
    Ok(())
}

/// Before layout: clamps raw writes, mirrors each group's model into its members and runs the
/// value widgets' own frame (drags ending with visibility, animations, parts).
pub(crate) fn sync(registry: &mut Registry) {
    let kept = FOLLOW.take(registry);
    let mut f = kept.unwrap_or_else(|| Follow::new(registry));
    let ranges = match registry.read_changes(&mut f.ranges) {
        Some(list) if f.started => {
            let mut list = list.to_vec();
            list.sort_unstable();
            list.dedup();
            let ranges: Vec<_> = list
                .into_iter()
                .filter_map(|e| Some((e, *registry.get::<UiRange>(e)?)))
                .collect();
            for &(e, r) in &ranges {
                match r.share {
                    Some(_) => f.members.insert(e),
                    None => f.members.remove(&e),
                };
            }
            ranges
        }
        _ => {
            let ranges = all::<UiRange>(registry);
            let shared = ranges.iter().filter(|(_, r)| r.share.is_some());
            f.members = shared.map(|&(e, _)| e).collect();
            ranges
        }
    };
    // Members whose group lost its head may lead now, unlogged.
    let mut members: Vec<(Entity, UiRange)> = f
        .members
        .iter()
        .filter_map(|&e| Some((e, *registry.get::<UiRange>(e)?)))
        .collect();
    members.sort_unstable_by_key(|&(e, _)| e);
    for &(e, r) in ranges.iter().chain(&members) {
        if r.share.is_none() || head(registry, e) == e {
            let n = r.normalized();
            if !n.same(&r) {
                registry.insert(e, (n,));
            }
        }
    }
    for &(e, _) in &members {
        let h = head(registry, e);
        if h != e {
            let m = *registry.get::<UiRange>(h).unwrap();
            let cur = *registry.get::<UiRange>(e).unwrap();
            let new = UiRange {
                share: cur.share,
                rounded: cur.rounded,
                ..m
            };
            if !new.same(&cur) {
                registry.insert(e, (new,));
            }
        }
    }
    let sliders = match registry.read_changes(&mut f.sliders) {
        Some(list) if f.started => {
            let mut list = list.to_vec();
            list.sort_unstable();
            list.dedup();
            list
        }
        _ => all::<UiSlider>(registry)
            .into_iter()
            .map(|(e, _)| e)
            .collect(),
    };
    slider::sync(registry, &sliders, &mut f.dragging);
    f.started = true;
    FOLLOW.put(registry, f);
    // shortcut: every scroll bar and progress bar is visited each frame; follow their change
    // logs when they are many.
    scroll_bar::sync(registry);
    progress::sync(registry);
}

/// What `sync` follows to visit only the ranges and sliders that changed.
pub(crate) static FOLLOW: luna_app::Slot<Follow> = luna_app::Slot::new();

pub(crate) struct Follow {
    ranges: luna_ecs::ChangeCursor,
    sliders: luna_ecs::ChangeCursor,
    /// Whether a first pass visited every range.
    started: bool,
    /// Ranges whose `share` names another range.
    members: std::collections::HashSet<Entity>,
    /// Sliders being dragged.
    dragging: std::collections::HashSet<Entity>,
}

impl Follow {
    fn new(registry: &mut Registry) -> Self {
        let r = registry.register::<UiRange>();
        let s = registry.register::<UiSlider>();
        Follow {
            ranges: registry.track_changes(r),
            sliders: registry.track_changes(s),
            started: false,
            members: Default::default(),
            dragging: Default::default(),
        }
    }
}

/// The theme items a value widget reads.
pub(crate) fn theme_items(registry: &Registry, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    slider::theme_items(registry, e)
        .or_else(|| scroll_bar::theme_items(registry, e))
        .or_else(|| progress::theme_items(registry, e))
}

/// The content minimum of a value widget.
pub(crate) fn measure_fn(registry: &Registry, e: Entity) -> Option<MeasureFn> {
    let min = if registry.get::<UiSlider>(e).is_some() {
        slider::minimum
    } else if registry.get::<UiScrollBar>(e).is_some() {
        scroll_bar::minimum
    } else if registry.get::<UiProgress>(e).is_some() {
        progress::minimum
    } else if registry.get::<UiTextureProgress>(e).is_some() {
        progress::texture_minimum
    } else {
        return None;
    };
    Some(MeasureFn {
        min,
        height_for_width: false,
    })
}

/// Whether `e` is a value widget (it draws from its components and size).
pub(crate) fn draws(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiSlider>(e).is_some()
        || registry.get::<UiScrollBar>(e).is_some()
        || registry.get::<UiProgress>(e).is_some()
        || registry.get::<UiTextureProgress>(e).is_some()
}

/// What a value widget draws under the node's own drawing, as `draw` blob bytes.
pub(crate) fn drawing(registry: &Registry, e: Entity) -> Vec<u8> {
    if registry.get::<UiNode>(e).is_none() || registry.get::<UiRange>(e).is_none() {
        return vec![];
    }
    let mut l = draw::DrawList::new();
    slider::draw(registry, e, &mut l);
    scroll_bar::draw(registry, e, &mut l);
    progress::draw(registry, e, &mut l);
    l.to_bytes()
}

/// Pointer input on node `n`; returns whether it took the record.
pub(crate) fn pointer(registry: &mut Registry, n: Entity, r: &InputEvent, at: [f32; 2]) -> bool {
    if registry.get::<UiRange>(n).is_none() {
        return false;
    }
    slider::pointer(registry, n, r, at) || scroll_bar::pointer(registry, n, r, at)
}

/// A key or gamepad record delivered to the focus owner `e`; `matches` tells whether it is an
/// input of an action. Applies a slider's or scroll bar's action; consuming it is the node's
/// `CONSUMES` blob.
pub(crate) fn key(
    registry: &mut Registry,
    e: Entity,
    r: &InputEvent,
    matches: &mut dyn FnMut(&mut Registry, &str) -> bool,
) {
    if registry.get::<UiRange>(e).is_none() {
        return;
    }
    slider::key(registry, e, r, matches);
    scroll_bar::key(registry, e, r, matches);
}

// Helpers shared by the value widgets.

fn cause_of(r: &InputEvent) -> u32 {
    if r.cause == INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_POINTER
    }
}

fn size_of(registry: &Registry, e: Entity) -> [f32; 2] {
    registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size)
}

fn is_rtl(registry: &Registry, e: Entity) -> bool {
    registry
        .get::<UiGlobal>(e)
        .is_some_and(|g| g.flags & GLOBAL_RTL != 0)
}

fn state(registry: &Registry, e: Entity, flag: u32) -> bool {
    registry
        .get::<UiState>(e)
        .is_some_and(|s| s.flags & flag != 0)
}

fn visible(registry: &Registry, e: Entity) -> bool {
    registry
        .get::<UiGlobal>(e)
        .is_some_and(|g| g.flags & GLOBAL_VISIBLE_IN_TREE != 0)
}

/// The size of texture `t` in texels; 0 × 0 without one.
fn texture_size(registry: &Registry, t: Option<Entity>) -> [f32; 2] {
    t.and_then(|t| registry.get::<draw::UiTexture>(t))
        .map_or([0.0; 2], |t| [t.width as f32, t.height as f32])
}

fn icon(registry: &Registry, e: Entity, name: &str) -> Option<Entity> {
    value(registry, e, DATA_ICON, name).entity()
}

fn style_box(registry: &Registry, e: Entity, name: &str) -> Option<(Entity, StyleBox)> {
    let b = value(registry, e, DATA_STYLEBOX, name).entity()?;
    Some((b, StyleBox::get(registry, b)?))
}

fn box_min(registry: &Registry, e: Entity, name: &str) -> [f32; 2] {
    style_box(registry, e, name).map_or([0.0; 2], |b| b.1.min_size())
}

/// Writes `v` unless `e` holds it already.
fn put<T: luna_ecs::Component + PartialEq>(registry: &mut Registry, e: Entity, v: T) {
    if registry.get::<T>(e) != Some(&v) {
        registry.insert(e, (v,));
    }
}

/// Which of `names` record `r` is an input of, as bits; a gamepad axis counts only the actions
/// it did not already hold (`held`, updated), so a stick acts once per push.
fn actions(
    registry: &mut Registry,
    r: &InputEvent,
    names: &[&str],
    held: &mut u8,
    matches: &mut dyn FnMut(&mut Registry, &str) -> bool,
) -> u8 {
    let mut hit = 0u8;
    for (i, n) in names.iter().enumerate() {
        if matches(registry, n) {
            hit |= 1 << i;
        }
    }
    if r.kind == luna_platform_module::INPUT_GAMEPAD_AXIS {
        let fresh = hit & !*held;
        *held = hit;
        fresh
    } else if r.flags & luna_platform_module::INPUT_PRESSED != 0 {
        hit
    } else {
        0
    }
}
