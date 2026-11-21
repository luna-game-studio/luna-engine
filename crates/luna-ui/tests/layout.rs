//! The layout pass: incremental work, height for width, parts and thread-count independence.

use luna_ecs::{Entity, Registry};
use luna_ui::layout::MeasureFn;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

fn stats(ui: &UiTestApp) -> UiLayoutStats {
    luna_ui::layout_stats(&ui.app.registry).unwrap()
}

/// Two sibling vboxes of `n` controls each under the screen.
fn two_panels(n: usize) -> (UiTestApp, [Entity; 2], Vec<Entity>) {
    let mut ui = UiTestApp::new();
    let panels = [(); 2].map(|_| ui.spawn("vbox", ui.root));
    let leaves = (0..n).map(|_| ui.spawn("control", panels[0])).collect();
    for _ in 0..n {
        ui.spawn("control", panels[1]);
    }
    ui.step();
    (ui, panels, leaves)
}

#[test]
fn an_unchanged_frame_measures_and_arranges_no_node() {
    let (mut ui, _, _) = two_panels(50);
    assert!(stats(&ui).arranged > 100);
    ui.step();
    let s = stats(&ui);
    assert_eq!((s.nodes, s.measured, s.arranged, s.rounds), (103, 0, 0, 0));
}

#[test]
fn a_leaf_change_relays_out_its_ancestors_and_siblings_only() {
    let (mut ui, [a, b], leaves) = two_panels(50);
    let b_rect = ui.get::<UiRect>(b);
    ui.place(leaves[10]).min_size = [0.0, 5.0];
    ui.step();
    let s = stats(&ui);
    // The leaf, its panel and the root are measured; the panel re-sorts its 50 children.
    assert_eq!(s.measured, 3);
    assert!(s.arranged <= 53, "{s:?}");
    assert_eq!(ui.position(leaves[11]), [0.0, 4.0 * 10.0 + 5.0 + 4.0]);
    assert_eq!(ui.get::<UiMeasure>(a).min, [0.0, 5.0 + 49.0 * 4.0]);
    assert_eq!(ui.get::<UiRect>(b), b_rect);
}

fn wrapping(_: &Registry, _: Entity, width: f32) -> [f32; 2] {
    // A paragraph of area 1000 at its width.
    [0.0, (1000.0 / width.max(1.0)).ceil()]
}

#[test]
fn a_height_that_follows_the_width_settles_within_the_frame() {
    let mut ui = UiTestApp::with(UiModule::default().measure(
        "wrapping",
        MeasureFn {
            min: wrapping,
            height_for_width: true,
        },
    ));
    let b = ui.spawn("vbox", ui.root);
    set_size(ui.registry(), b, [100.0, 50.0], false).unwrap();
    let c = ui.spawn("control", b);
    let kind = ui.registry().intern("wrapping").0;
    ui.get_mut::<UiKind>(c).kind = kind;
    ui.step();
    assert_eq!(ui.size(c), [100.0, 10.0]);
    assert_eq!(ui.size(b), [100.0, 50.0]);
    assert_eq!(stats(&ui).rounds, 2);
    assert_eq!(stats(&ui).rounds_overflow, 0);
}

fn greedy(_: &Registry, _: Entity, width: f32) -> [f32; 2] {
    // Wants one pixel more than it has, up to 6.
    [(width + 1.0).min(6.0), 0.0]
}

#[test]
fn height_for_width_work_beyond_four_rounds_finishes_next_frame() {
    let mut ui = UiTestApp::with(UiModule::default().measure(
        "greedy",
        MeasureFn {
            min: greedy,
            height_for_width: true,
        },
    ));
    let b = ui.spawn("hbox", ui.root);
    let c = ui.spawn("control", b);
    set_size(ui.registry(), b, [100.0, 100.0], false).unwrap();
    ui.step();
    let kind = ui.registry().intern("greedy").0;
    ui.get_mut::<UiKind>(c).kind = kind;
    ui.step();
    assert_eq!(ui.size(c)[0], 4.0);
    assert_eq!((stats(&ui).rounds, stats(&ui).rounds_overflow), (4, 1));
    ui.step();
    assert_eq!(ui.size(c)[0], 6.0);
    assert_eq!((stats(&ui).rounds, stats(&ui).rounds_overflow), (3, 1));
}

#[test]
fn parts_top_level_and_hidden_children_are_not_arranged() {
    let mut ui = UiTestApp::new();
    let b = ui.spawn("hbox", ui.root);
    set_size(ui.registry(), b, [100.0, 100.0], false).unwrap();
    let child = ui.spawn("control", b);
    ui.place(child).min_size = [20.0, 20.0];
    let part = ui.spawn("control", b);
    ui.get_mut::<UiNode>(part).flags |= NODE_PART;
    ui.registry().insert(
        part,
        (UiPart {
            owner: Some(b),
            part: 0,
        },),
    );
    ui.place(part).offsets = [5.0, 5.0, 35.0, 35.0];
    ui.place(part).min_size = [50.0, 0.0];
    let top = ui.spawn("control", b);
    ui.get_mut::<UiNode>(top).flags |= NODE_TOP_LEVEL;
    ui.place(top).anchors = [1.0, 1.0, 1.0, 1.0];
    let hidden = ui.spawn("control", b);
    ui.place(hidden).min_size = [30.0, 0.0];
    ui.get_mut::<UiCanvas>(hidden).visible = false;
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(b).min, [20.0, 20.0]);
    assert_eq!(ui.get::<UiRect>(child).position, [0.0, 0.0]);
    let part_rect = ui.get::<UiRect>(part);
    assert_eq!(
        (part_rect.position, part_rect.size),
        ([5.0, 5.0], [50.0, 30.0])
    );
    assert_eq!(ui.position(top), [1920.0, 1080.0]);

    ui.get_mut::<UiCanvas>(hidden).visible = true;
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(b).min, [54.0, 20.0]);
    assert_eq!(ui.position(hidden), [24.0, 0.0]);
}

#[test]
fn a_container_passes_its_maximum_to_its_children() {
    let mut ui = UiTestApp::new();
    let b = ui.spawn("vbox", ui.root);
    let c = ui.spawn("control", b);
    set_size(ui.registry(), b, [100.0, 100.0], false).unwrap();
    ui.place(b).max_size = [50.0, -1.0];
    ui.step();
    assert_eq!(ui.size(b), [50.0, 100.0]);
    assert_eq!(ui.get::<UiMeasure>(c).max, [50.0, -1.0]);
    assert_eq!(ui.size(c), [50.0, 0.0]);
}

/// A tree wide enough to lay out levels in parallel: 100 hboxes of 10 children with varied
/// minimums, ratios and flags under a vbox.
fn wide(ui: &mut UiTestApp) {
    let v = ui.spawn("vbox", ui.root);
    ui.place(v).anchors = [0.0, 0.0, 1.0, 1.0];
    for i in 0..100 {
        let h = ui.spawn("hbox", v);
        ui.get_mut::<UiBox>(h).alignment = (i % 3) as u8;
        for j in 0..10 {
            let c = ui.spawn("control", h);
            let p = ui.place(c);
            p.min_size = [((i * 7 + j * 3) % 23) as f32 + 0.5, (j % 5) as f32];
            p.stretch_ratio = 1.0 + (j % 4) as f32 * 0.7;
            p.size_flags = [
                if (i + j) % 3 == 0 {
                    SIZE_FILL
                } else {
                    SIZE_FILL | SIZE_EXPAND
                },
                [SIZE_FILL, SIZE_SHRINK_CENTER, SIZE_SHRINK_END][j % 3],
            ];
        }
    }
}

/// Every node's outputs and the event log after two frames (the second resizes the screen),
/// laid out on `threads` threads.
type Outputs = Vec<(UiRect, UiGlobal, UiMeasure)>;
type Log = Vec<(u64, u32, u64, [f64; 4])>;

fn run(threads: usize) -> (Outputs, Log) {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    let mut ui = UiTestApp::new();
    wide(&mut ui);
    pool.install(|| ui.step());
    set_screen_size(ui.registry(), [1001.0, 777.0], 1.0);
    pool.install(|| ui.step());
    let order = PreOrder::build(&ui.app.registry, ui.root);
    let outputs = order
        .entities
        .iter()
        .map(|&e| (ui.get(e), ui.get(e), ui.get(e)))
        .collect();
    let log = ui
        .events()
        .iter()
        .map(|(ev, _)| (ev.seq, ev.kind, ev.source.unwrap().to_bits(), ev.f))
        .collect();
    (outputs, log)
}

#[test]
fn rects_and_events_are_the_same_on_one_and_eight_threads() {
    let one = run(1);
    assert!(one.1.len() > 1000);
    assert_eq!(one, run(8));
}

#[test]
fn a_tree_change_rebuilds_only_the_pre_order_of_its_root() {
    let (mut ui, [a, _], _) = two_panels(50);
    let other = spawn_root(ui.registry(), ROOT_WINDOW, [200.0, 200.0]);
    let other_kid = ui.spawn("control", other);
    ui.step();
    assert_eq!(stats(&ui).rebuilt, 2, "a new root builds its own pre-order");

    let leaf = ui.spawn("control", a);
    ui.step();
    assert_eq!(stats(&ui).rebuilt, 104, "the screen root's tree only");

    ui.registry().despawn(other_kid);
    ui.step();
    assert_eq!(stats(&ui).rebuilt, 1, "the window root's tree only");

    // An entity outside the UI changes the hierarchy: no tree is rebuilt.
    let (x, y) = (ui.registry().spawn_empty(), ui.registry().spawn_empty());
    ui.registry().attach(y, x, None).unwrap();
    ui.step();
    assert_eq!(stats(&ui).rebuilt, 0);

    // A node moved from one root to another rebuilds both.
    ui.registry().attach(leaf, other, None).unwrap();
    ui.step();
    assert_eq!(stats(&ui).rebuilt, 103 + 2);
    assert_eq!(ui.position(leaf), [0.0, 0.0]);
    assert_eq!(stats(&ui).nodes, 105);
}

#[test]
fn only_labels_and_buttons_whose_text_wraps_are_measured_again_at_their_new_width() {
    let mut ui = UiTestApp::new();
    let b = ui.spawn("vbox", ui.root);
    set_size(ui.registry(), b, [400.0, 300.0], false).unwrap();
    let mut nodes = vec![];
    for kind in ["label", "button"] {
        let e = ui.spawn(kind, b);
        text::set_text(ui.registry(), e, "some words to show");
        nodes.push(e);
    }
    ui.step();
    set_size(ui.registry(), b, [300.0, 300.0], false).unwrap();
    ui.step();
    assert_eq!(stats(&ui).rounds, 1, "no text wraps");

    for (i, &e) in nodes.iter().enumerate() {
        ui.get_mut::<text::UiLabel>(e).autowrap = text::AUTOWRAP_WORD;
        ui.step();
        let width = 280.0 - 20.0 * i as f32;
        set_size(ui.registry(), b, [width, 300.0], false).unwrap();
        ui.step();
        assert_eq!(stats(&ui).rounds, 2, "a wrapping text follows its width");
        ui.get_mut::<text::UiLabel>(e).autowrap = text::AUTOWRAP_OFF;
        ui.step();
    }
}

#[test]
fn runtime_measure_changes_only_when_registered_or_invalidated() {
    let mut ui = UiTestApp::new();
    let node = ui.spawn("control", ui.root);
    let kind = ui.registry().intern("runtime_measured").0;
    ui.get_mut::<UiKind>(node).kind = kind;
    ui.step();
    assert_eq!(layout::content_min(ui.registry(), node), [0.0, 0.0]);

    layout::register_measure(
        ui.registry(),
        kind,
        MeasureFn {
            min: |w, e, _| {
                w.get::<UiPlace>(e).unwrap().offsets[..2]
                    .try_into()
                    .unwrap()
            },
            height_for_width: false,
        },
    );
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(node).min, [0.0, 0.0]);

    // A custom property can live on any component the measure reads.
    ui.get_mut::<UiMouse>(node).filter = MOUSE_IGNORE;
    layout::register_measure(
        ui.registry(),
        kind,
        MeasureFn {
            min: |w, e, _| [w.get::<UiMouse>(e).unwrap().filter as f32 + 7.0, 19.0],
            height_for_width: false,
        },
    );
    ui.step();
    assert_eq!(
        ui.get::<UiMeasure>(node).min,
        [MOUSE_IGNORE as f32 + 7.0, 19.0]
    );

    ui.get_mut::<UiMouse>(node).filter = MOUSE_STOP;
    layout::invalidate(ui.registry(), node);
    ui.step();
    assert_eq!(
        ui.get::<UiMeasure>(node).min,
        [MOUSE_STOP as f32 + 7.0, 19.0]
    );
    ui.step();
    assert_eq!((stats(&ui).measured, stats(&ui).arranged), (0, 0));

    layout::unregister_measure(ui.registry(), kind);
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(node).min, [0.0, 0.0]);
}

#[test]
fn runtime_arranger_places_its_parts_and_restores_ordinary_placement_when_removed() {
    use layout::arrangers::Me;
    use layout::{ArrangerChild, ArrangerFn};

    fn measure(
        _: &Registry,
        _: Entity,
        _: [f32; 2],
        kids: &[ArrangerChild],
    ) -> ([f32; 2], [f32; 2]) {
        let width = kids.iter().map(|k| k.kid.bound_min()[0]).sum();
        ([width, 15.0], [width, 15.0])
    }

    fn slots(
        _: &Registry,
        _: Entity,
        size: [f32; 2],
        _: &Me,
        kids: &[ArrangerChild],
    ) -> Vec<UiRect> {
        let mut right = size[0];
        kids.iter()
            .map(|k| {
                let width = k.kid.bound_min()[0];
                right -= width;
                UiRect {
                    position: [right, 0.0],
                    size: [width, size[1]],
                }
            })
            .collect()
    }

    let mut ui = UiTestApp::new();
    let root = ui.root;
    let panel = ui.spawn("control", root);
    let child = ui.spawn("control", panel);
    let part = ui.spawn("control", panel);
    set_size(ui.registry(), panel, [100.0, 35.0], false).unwrap();
    ui.place(child).min_size = [20.0, 0.0];
    ui.place(part).min_size = [30.0, 0.0];
    ui.get_mut::<UiNode>(part).flags |= NODE_PART;
    ui.registry().insert(
        part,
        (UiPart {
            owner: Some(panel),
            part: 0,
        },),
    );
    let name = ui.registry().intern("reverse_row").0;
    set_props(
        ui.registry(),
        panel,
        &serde_json::json!({"UiArranger": {"arranger": "reverse_row"}}),
    )
    .unwrap();
    ui.step();
    assert_eq!(ui.position(part), [0.0, 0.0]);

    assert!(layout::register_arranger(
        ui.registry(),
        name,
        ArrangerFn { measure, slots }
    ));
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(panel).min, [50.0, 15.0]);
    assert_eq!(ui.position(child), [80.0, 0.0]);
    assert_eq!(ui.position(part), [50.0, 0.0]);
    assert_eq!(
        layout::slot_of(ui.registry(), part).unwrap().1.size,
        [30.0, 35.0]
    );

    ui.get_mut::<UiCanvas>(child).visible = false;
    ui.step();
    assert_eq!(ui.position(part), [70.0, 0.0]);
    assert_eq!(ui.get::<UiMeasure>(panel).min, [30.0, 15.0]);

    assert!(layout::unregister_arranger(ui.registry(), name));
    ui.step();
    assert_eq!(ui.position(part), [0.0, 0.0]);
    assert_eq!(ui.get::<UiMeasure>(panel).min, [0.0, 0.0]);
}
