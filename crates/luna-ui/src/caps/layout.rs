//! `ui.layout.explain`, `ui.stats` and `ui.find`.

use luna_app::reflect;
use luna_app::{App, CapError, CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use luna_ecs::{Component, Entity, Registry};
use serde_json::{Value, json};

use super::{ROOT, desc, entity_schema, invalid, node_at};
use crate::layout::arrangers::Arranger;
use crate::*;

fn reflected<T: Component>(w: &Registry, v: &T) -> Value {
    // SAFETY: a component is plain data of exactly its descriptor's size.
    let bytes = unsafe { std::slice::from_raw_parts(v as *const T as *const u8, size_of::<T>()) };
    reflect::read(w, &T::descriptor(), bytes).unwrap()
}

fn rect_json(r: &UiRect) -> Value {
    json!({"position": r.position, "size": r.size})
}

fn arranger_json(w: &Registry, a: &Arranger) -> Value {
    match a {
        Arranger::Box(b) => json!({"box": reflected(w, b)}),
        Arranger::Center(c) => json!({"center": reflected(w, c)}),
        Arranger::Panel(p) => json!({"panel": {"min": p.min, "offset": p.offset}}),
        Arranger::Margin(m) => json!({"margin": m.0}),
        Arranger::Aspect(a) => json!({"aspect": reflected(w, a)}),
        Arranger::Flow(f) => json!({"flow": reflected(w, &f.flow), "separation": f.sep}),
        Arranger::Grid(g) => json!({"grid": {"columns": g.columns, "separation": g.sep}}),
        Arranger::Split(s) => {
            json!({"split": reflected(w, &s.split), "separation": s.sep, "offsets": s.offsets})
        }
        Arranger::Foldable(f) => {
            json!({"foldable": {"folded": f.folded, "title": f.title, "panel": f.panel}})
        }
        Arranger::Dialog(d) => {
            json!({"dialog": {"panel": d.panel, "separation": d.sep, "row": d.row}})
        }
        Arranger::TabBar(b) => json!({"tab_bar": {"tabs": b.tabs.len(), "current": b.bar.current}}),
        Arranger::TabContainer(t) => {
            json!({"tab_container": {"tabs": t.tabs, "header": t.header()}})
        }
        Arranger::Menu(m) => json!({"menu": {"panel": m.panel, "min": m.min}}),
        Arranger::Scroll(s) => {
            json!({"scroll": {"modes": s.modes, "margins": s.margins, "scroll": s.scroll}})
        }
        Arranger::ItemList(l) => {
            json!({"item_list": {"margins": l.margins, "scroll": l.scroll, "wrap": l.wrap}})
        }
        Arranger::GraphEdit(g) => json!({"graph_edit": {"zoom": g.zoom, "scroll": g.scroll}}),
        Arranger::GraphElement => json!({"graph_element": {}}),
        Arranger::GraphNode(n) => {
            json!({"graph_node": {"panel": n.panel, "title": n.title, "separation": n.sep}})
        }
        Arranger::GraphFrame(f) => json!({"graph_frame": {"panel": f.panel, "title": f.title}}),
    }
}

fn explain(app: &mut App, args: Value) -> Result<Value, CapError> {
    let e = node_at(app, &args, "entity")?;
    let w = &app.registry;
    let place = w.get::<UiPlace>(e).copied().unwrap_or_default();
    let m = w.get::<UiMeasure>(e).copied().unwrap_or_default();
    let rect = w.get::<UiRect>(e).copied().unwrap_or_default();
    let parent = tree::parent(w, e);
    let top = w
        .get::<UiNode>(e)
        .is_some_and(|n| n.flags & NODE_TOP_LEVEL != 0);
    let (placed_by, slot, rounding) = match layout::slot_of(w, e) {
        Some((a, slot)) => (a.name(), Some(rect_json(&slot)), a.rounding()),
        None if parent.is_none() => ("root", None, "the root's logical size"),
        None => (
            "anchors",
            None,
            "edges are offset + anchor × parent size, unrounded; below the minimum (then above \
             the maximum) the grow direction decides which edges move; mirrored under RTL",
        ),
    };
    Ok(json!({
        "entity": e.to_bits(),
        "parent": parent.map(Entity::to_bits),
        "placed_by": placed_by,
        "top_level": top,
        "place": reflected(w, &place),
        "measure": {
            "content_min": layout::content_min(w, e),
            "min": m.min,
            "desired": m.desired,
            "max": m.max,
        },
        "arranger": Arranger::of(w, e).as_ref().map(|a| arranger_json(w, a)),
        "slot": slot,
        "rect": rect_json(&rect),
        "rounding": rounding,
    }))
}

/// The shown nodes whose text holds `text`, in entity order.
fn find(app: &mut App, args: Value) -> Result<Value, CapError> {
    let Some(want) = args.get("text").and_then(Value::as_str) else {
        return Err(invalid("`text` must be a string"));
    };
    let w = &mut app.registry;
    let mut nodes = vec![];
    let mut q = w.query::<(Entity, &UiGlobal)>();
    q.for_each(w, |(e, g)| {
        if g.flags & GLOBAL_VISIBLE_IN_TREE != 0 {
            nodes.push((e, g.xform));
        }
    });
    nodes.sort_unstable_by_key(|(e, _)| *e);
    let w = &app.registry;
    let found: Vec<Value> = nodes
        .into_iter()
        .filter_map(|(e, x)| {
            let shown = text::shown(w, e);
            let [width, height] = w.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
            (!shown.is_empty() && shown.contains(want)).then(|| {
                json!({"entity": e.to_bits(), "text": shown, "rect": [x[4], x[5], width, height]})
            })
        })
        .collect();
    Ok(json!({ "nodes": found }))
}

fn stats(app: &mut App, _: Value) -> Result<Value, CapError> {
    let s = crate::layout::LAYOUT_STATS
        .read(&app.registry)
        .map(|s| *s)
        .unwrap_or_default();
    Ok(json!({"layout": {
        "nodes": s.nodes,
        "measured": s.measured,
        "arranged": s.arranged,
        "rounds": s.rounds,
        "rounds_overflow": s.rounds_overflow,
        "measure_ms": s.measure_ms,
        "arrange_ms": s.arrange_ms,
        "shaped_paragraphs": s.shaped_paragraphs,
        "rebuilt": s.rebuilt,
    }, "draw": super::draw::stats(&app.registry),
    "a11y": {"described": crate::a11y::DESCRIBED.read(&app.registry).map_or(0, |d| *d)}}))
}

pub(crate) fn register(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    ctx.capability(
        CapabilityDesc {
            idempotent: true,
            input_schema: json!({"type": "object", "required": ["text"], "properties": {
                "text": {"type": "string", "description": "Text the node shows, or a part of it."},
            }}),
            examples: vec![Example::new(json!({"text": "OK"}), "nodes showing OK")],
            ..desc(
                "ui.find",
                Effects::ReadOnly,
                "Find UI text",
                "Finds the shown UI nodes whose text holds a string, in the language shown.",
                "Matches what a node shows: a bound message resolved in the active language (a \
                 key itself is not matched), else its `luna-ui::text` blob; a line edit's text is \
                 what the player typed. Returns `nodes`: `entity`, `text` and `rect` (x, y in its \
                 root's logical units, then width and height), in entity order.",
            )
        },
        find,
    )?;
    ctx.capability(
        CapabilityDesc {
            idempotent: true,
            input_schema: json!({"type": "object", "required": ["entity"], "properties": {
                "entity": entity_schema("UI node."),
            }}),
            examples: vec![Example::new(json!({"entity": ROOT}), "the screen root")],
            ..desc(
                "ui.layout.explain",
                Effects::ReadOnly,
                "Explain UI layout",
                "Explains why a UI node has its rect: placement, measure, arranger slot and rounding.",
                "`placed_by` is `root`, `anchors` or the parent's arranger (`box`, `center`), \
                 whose `slot` the node was fitted into. `measure` holds the content minimum, the \
                 combined minimum, desired and maximum sizes; `arranger` is the node's own \
                 (Godot: Container sorting, `fit_child_in_rect`, combined minimum size).",
            )
        },
        explain,
    )?;
    ctx.capability(
        CapabilityDesc {
            idempotent: true,
            input_schema: json!({"type": "object", "properties": {}}),
            examples: vec![Example::new(json!({}), "counters of the last frame")],
            ..desc(
                "ui.stats",
                Effects::ReadOnly,
                "UI stats",
                "Reports how much UI work the last frame did: nodes measured, arranged and \
                 painted, primitives, batches, draws, uploaded bytes, time.",
                "`layout.nodes` counts nodes under roots; `measured` and `arranged` are the nodes \
                 the last layout visited (0 when nothing changed); `rounds` above 1 means heights \
                 followed widths; `rounds_overflow` counts frames that left such work for the \
                 next frame. `draw.painted_nodes` counts nodes whose drawing was rebuilt (an \
                 unchanged frame paints and uploads nothing); `draw.draws` is one per batch \
                 whatever the node count; draw counters are 0 while no renderer runs. \
                 `a11y.described` counts the nodes screen readers had described again.",
            )
        },
        stats,
    )
}
