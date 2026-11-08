//! Placement, sizing and transforms of plain controls, with Godot's expected values.

use luna_app::App;
use luna_ecs::Entity;
use luna_ui::*;

struct Ui {
    app: App,
    root: Entity,
}

impl Ui {
    fn new() -> Self {
        let mut app = App::new();
        app.add_module(UiModule).unwrap();
        let root = screen_root(&mut app.world).unwrap();
        app.world.get_mut::<UiRoot>(root).unwrap().size = [1024.0, 600.0];
        Ui { app, root }
    }

    fn control(&mut self, parent: Entity) -> Entity {
        spawn(&mut self.app.world, "control", Some(parent)).unwrap()
    }

    fn place(&mut self, e: Entity) -> &mut UiPlace {
        self.app.world.get_mut::<UiPlace>(e).unwrap()
    }

    /// The rect after a frame's layout, as (x, y, width, height).
    fn rect(&mut self, e: Entity) -> [f32; 4] {
        self.app.update();
        let r = self.app.world.get::<UiRect>(e).unwrap();
        [r.position[0], r.position[1], r.size[0], r.size[1]]
    }

    fn size(&mut self, e: Entity) -> [f32; 2] {
        let [_, _, w, h] = self.rect(e);
        [w, h]
    }
}

fn approx(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4)
}

macro_rules! assert_approx {
    ($a:expr, $b:expr) => {{
        let (a, b) = ($a, $b);
        assert!(approx(&a, &b), "{a:?} != {b:?}");
    }};
}

#[test]
fn custom_minimum_size_bounds_the_size_from_below() {
    let mut ui = Ui::new();
    let c = ui.control(ui.root);
    ui.place(c).min_size = [4.0, 2.0];
    assert_approx!(ui.size(c), [4.0, 2.0]);

    set_size(&mut ui.app.world, c, [5.0, 4.0], false).unwrap();
    assert_approx!(ui.size(c), [5.0, 4.0]);
    set_size(&mut ui.app.world, c, [1.0, 1.0], false).unwrap();
    assert_approx!(ui.size(c), [4.0, 2.0]);
    set_size(&mut ui.app.world, c, [3.0, 3.0], false).unwrap();
    assert_approx!(ui.size(c), [4.0, 3.0]);
    set_size(&mut ui.app.world, c, [10.0, 0.1], false).unwrap();
    assert_approx!(ui.size(c), [10.0, 2.0]);
}

#[test]
fn custom_maximum_size_bounds_the_size_from_above_and_wins_over_the_minimum() {
    let mut ui = Ui::new();
    let c = ui.control(ui.root);
    ui.place(c).max_size = [4.0, 2.0];
    for (asked, got) in [
        ([4.0, 2.0], [4.0, 2.0]),
        ([3.0, 1.0], [3.0, 1.0]),
        ([5.0, 4.0], [4.0, 2.0]),
        ([5.0, 1.0], [4.0, 1.0]),
        ([3.0, 3.0], [3.0, 2.0]),
    ] {
        set_size(&mut ui.app.world, c, asked, false).unwrap();
        assert_approx!(ui.size(c), got);
    }
    ui.place(c).min_size = [5.0, 3.0];
    assert_approx!(ui.size(c), [4.0, 2.0]);
}

#[test]
fn a_parent_propagating_its_maximum_bounds_its_children() {
    let mut ui = Ui::new();
    let c = ui.control(ui.root);
    ui.place(c).max_size = [4.0, 2.0];
    let child = ui.control(c);
    ui.app.update();
    assert_eq!(ui.app.world.get::<UiMeasure>(child).unwrap().max, [-1.0, -1.0]);
    set_size(&mut ui.app.world, child, [5.0, 3.0], false).unwrap();
    assert_approx!(ui.size(child), [5.0, 3.0]);

    ui.place(c).propagate_max = true;
    ui.app.update();
    assert_eq!(ui.app.world.get::<UiMeasure>(child).unwrap().max, [4.0, 2.0]);
    set_size(&mut ui.app.world, child, [5.0, 3.0], false).unwrap();
    assert_approx!(ui.size(child), [4.0, 2.0]);
    set_size(&mut ui.app.world, child, [3.0, 1.0], false).unwrap();
    assert_approx!(ui.size(child), [3.0, 1.0]);
}

#[test]
fn growing_to_the_minimum_moves_the_edges_the_grow_direction_names() {
    for (axis, grow, min, rect) in [
        (0, GROW_BEGIN, [2.0, 2.0], [-1.0, 0.0, 2.0, 2.0]),
        (1, GROW_BEGIN, [4.0, 3.0], [0.0, -2.0, 4.0, 3.0]),
        (0, GROW_END, [5.0, 3.0], [0.0, 0.0, 5.0, 3.0]),
        (1, GROW_END, [4.0, 4.0], [0.0, 0.0, 4.0, 4.0]),
        (0, GROW_BOTH, [2.0, 4.0], [-0.5, 0.0, 2.0, 4.0]),
        (1, GROW_BOTH, [6.0, 3.0], [0.0, -1.0, 6.0, 3.0]),
    ] {
        let mut ui = Ui::new();
        let c = ui.control(ui.root);
        assert_eq!(ui.place(c).grow, [GROW_END, GROW_END]);
        set_size(&mut ui.app.world, c, [1.0, 1.0], false).unwrap();
        ui.place(c).grow[axis] = grow;
        ui.place(c).min_size = min;
        assert_approx!(ui.rect(c), rect);
    }
}

/// A 2 × 2 control with one child.
fn anchoring() -> (Ui, Entity, Entity) {
    let mut ui = Ui::new();
    let c = ui.control(ui.root);
    let child = ui.control(c);
    set_size(&mut ui.app.world, c, [2.0, 2.0], false).unwrap();
    (ui, c, child)
}

fn anchor(ui: &mut Ui, e: Entity, side: usize, value: f32) {
    set_anchor(&mut ui.app.world, e, side, value, true, true).unwrap();
}

#[test]
fn anchors_without_offsets_span_fractions_of_the_parent() {
    let (mut ui, _, child) = anchoring();
    anchor(&mut ui, child, 2, 0.75);
    anchor(&mut ui, child, 3, 0.1);
    assert_approx!(ui.rect(child), [0.0, 0.0, 1.5, 0.2]);
    anchor(&mut ui, child, 0, 0.5);
    anchor(&mut ui, child, 1, 0.01);
    assert_approx!(ui.rect(child), [1.0, 0.02, 0.5, 0.18]);
}

#[test]
fn offsets_add_to_the_anchored_edges() {
    let (mut ui, _, child) = anchoring();
    ui.place(child).offsets[2] = 0.33;
    ui.place(child).offsets[3] = 0.2;
    assert_approx!(ui.rect(child), [0.0, 0.0, 0.33, 0.2]);
    ui.place(child).offsets[0] = 0.1;
    ui.place(child).offsets[1] = 0.05;
    assert_approx!(ui.rect(child), [0.1, 0.05, 0.23, 0.15]);
    for (side, a) in [(2, 0.5), (3, 0.3), (0, 0.2), (1, 0.1)] {
        anchor(&mut ui, child, side, a);
    }
    assert_approx!(ui.rect(child), [0.5, 0.25, 0.83, 0.55]);
    ui.place(child).offsets = [-0.33, -0.16, -0.1, -0.01];
    assert_approx!(ui.rect(child), [0.07, 0.04, 0.83, 0.55]);
}

#[test]
fn anchored_rects_follow_the_parent_size() {
    let (mut ui, c, child) = anchoring();
    ui.place(child).offsets = [0.05, 0.1, -0.05, 0.1];
    for (side, a) in [(2, 0.3), (3, 0.85), (0, 0.2), (1, 0.55)] {
        anchor(&mut ui, child, side, a);
    }
    assert_approx!(ui.rect(child), [0.45, 1.2, 0.1, 0.6]);
    set_size(&mut ui.app.world, c, [4.0, 1.0], false).unwrap();
    assert_approx!(ui.rect(child), [0.85, 0.65, 0.3, 0.3]);
}

#[test]
fn rotation_scale_and_pivot_apply_after_layout_and_carry_to_children() {
    let mut ui = Ui::new();
    let c = ui.control(ui.root);
    let child = ui.control(c);
    let global = |ui: &mut Ui, e| {
        ui.app.update();
        ui.app.world.get::<UiGlobal>(e).unwrap().xform
    };
    set_position(&mut ui.app.world, c, [1.0, 1.0], false).unwrap();
    assert_approx!(global(&mut ui, c), [1.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
    assert_approx!(global(&mut ui, child), [1.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
    set_position(&mut ui.app.world, c, [2.0, 2.0], false).unwrap();
    let t = UiTransform {
        scale: [4.0, 4.0],
        ..UiTransform::default()
    };
    ui.app.world.insert(c, (t,));
    assert_approx!(global(&mut ui, c), [4.0, 0.0, 0.0, 4.0, 2.0, 2.0]);
    let t = UiTransform {
        rotation: std::f32::consts::FRAC_PI_2,
        ..UiTransform::default()
    };
    ui.app.world.insert(c, (t,));
    assert_approx!(global(&mut ui, c), [0.0, 1.0, -1.0, 0.0, 2.0, 2.0]);
    ui.app.world.get_mut::<UiTransform>(c).unwrap().pivot = [1.0, 0.0];
    assert_approx!(global(&mut ui, c), [0.0, 1.0, -1.0, 0.0, 3.0, 1.0]);
    assert_approx!(ui.rect(c), [2.0, 2.0, 0.0, 0.0]);
}
