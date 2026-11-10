//! Arranging a graph edit's nodes (Godot's GraphEditArranger, made deterministic): the
//! selected graph nodes, or all of them when none is selected, are laid out in layers along
//! their connections.
//!
//! A node's layer is the longest path to it from the nodes nothing (arranged) feeds; the
//! nodes of a cycle go to the first layer. Layers go left to right from the first node's
//! offset, as far apart as the widest node of a layer plus 100, a node narrower than half the
//! widest one aligned to the layer's right. In a layer the nodes are ordered by the mean place
//! of the nodes feeding them (child order breaking ties) and stacked 100 apart, each as near
//! the mean height of the nodes feeding it as the one above lets it.

use luna_ecs::{Entity, Registry};

use crate::widgets::graph::{
    UiGraphEdit, UiGraphElement, edit_of, emit_f, graph_elements, set_position_offset_by, size_of,
    snapped, snapping,
};
use crate::widgets::graph_connect::graph_connections;
use crate::widgets::graph_node::UiGraphNode;
use crate::*;

const GAP_V: f32 = 100.0;
const GAP_H: f32 = 100.0;

/// Arranges the nodes of graph edit `g` (Godot's `arrange_nodes`): `begin_node_move`, then per
/// arranged node in child order `position_offset_changed` (snapped while snapping is on) and
/// `dragged` (`f0..f3` from, to), then `end_node_move`. An error when `g` is no graph edit.
pub fn arrange_graph_nodes(registry: &mut Registry, g: Entity) -> Result<(), String> {
    edit_of(registry, g)?;
    arrange(registry, g, events::CAUSE_API);
    Ok(())
}

pub(crate) fn arrange(registry: &mut Registry, g: Entity, cause: u32) {
    let Some(s) = registry.get::<UiGraphEdit>(g).copied() else {
        return;
    };
    let nodes: Vec<Entity> = graph_elements(registry, g)
        .into_iter()
        .filter(|&e| registry.get::<UiGraphNode>(e).is_some())
        .collect();
    let selected = |e: &Entity| {
        registry
            .get::<UiGraphElement>(*e)
            .is_some_and(|el| el.selected)
    };
    let mut arranged: Vec<Entity> = nodes.iter().copied().filter(selected).collect();
    if arranged.is_empty() {
        arranged = nodes;
    }
    if arranged.is_empty() {
        return;
    }
    let index = |e: Entity| arranged.iter().position(|&x| x == e);
    // The arranged nodes feeding each arranged node, by index.
    let mut upper: Vec<Vec<usize>> = vec![vec![]; arranged.len()];
    for c in graph_connections(registry, g) {
        if let (Some(a), Some(b)) = (index(c.from), index(c.to))
            && a != b
            && !upper[b].contains(&a)
        {
            upper[b].push(a);
        }
    }
    let layers = layering(&upper);
    let layers = ordered(layers, &upper);
    let offsets: Vec<[f32; 2]> = arranged
        .iter()
        .map(|&e| registry.get::<UiGraphElement>(e).unwrap().position_offset)
        .collect();
    let sizes: Vec<[f32; 2]> = arranged.iter().map(|&e| size_of(registry, e)).collect();
    let origin = offsets[layers[0][0]];
    let mut pos = vec![[0.0f32; 2]; arranged.len()];
    let mut x = origin[0];
    for layer in &layers {
        let widest = layer.iter().map(|&i| sizes[i][0]).fold(0.0, f32::max);
        let mut y = origin[1];
        for &i in layer {
            let [w, h] = sizes[i];
            let want = if upper[i].is_empty() {
                y
            } else {
                let mean = upper[i].iter().map(|&u| pos[u][1]).sum::<f32>() / upper[i].len() as f32;
                mean.max(y)
            };
            let left = if w < widest / 2.0 { x + widest - w } else { x };
            pos[i] = [left, want];
            y = want + h + GAP_V;
        }
        x += widest + GAP_H;
    }
    let ev = events::event(registry, "begin_node_move", cause, g);
    events::emit(registry, ev, &[]);
    for (i, &e) in arranged.iter().enumerate() {
        let from = offsets[i];
        let to = if s.snapping_enabled {
            snapped(pos[i], snapping(&s))
        } else {
            pos[i]
        };
        let el = *registry.get::<UiGraphElement>(e).unwrap();
        registry.insert(
            e,
            (UiGraphElement {
                drag_from: from,
                ..el
            },),
        );
        set_position_offset_by(registry, e, to, cause);
        emit_f(
            registry,
            "dragged",
            cause,
            e,
            &[from[0], from[1], to[0], to[1]],
        );
    }
    let ev = events::event(registry, "end_node_move", cause, g);
    events::emit(registry, ev, &[]);
}

/// Godot's `_layering`: each pass places the nodes whose feeders are all in earlier layers; a
/// pass placing none means a cycle, whose nodes join the first layer.
fn layering(upper: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let n = upper.len();
    let mut layer_of = vec![usize::MAX; n];
    let mut layers: Vec<Vec<usize>> = vec![];
    loop {
        let current = layers.len();
        let placed: Vec<usize> = (0..n)
            .filter(|&i| {
                layer_of[i] == usize::MAX && upper[i].iter().all(|&u| layer_of[u] < current)
            })
            .collect();
        if placed.is_empty() {
            break;
        }
        for &i in &placed {
            layer_of[i] = current;
        }
        layers.push(placed);
    }
    let rest: Vec<usize> = (0..n).filter(|&i| layer_of[i] == usize::MAX).collect();
    if layers.is_empty() {
        layers.push(vec![]);
    }
    layers[0].extend(rest);
    layers
}

/// Each layer after the first ordered by the mean place of its nodes' feeders in their
/// layers; nodes fed by nothing there keep their place, ties keep child order.
fn ordered(mut layers: Vec<Vec<usize>>, upper: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let mut place = vec![0.0f32; upper.len()];
    for (li, layer) in layers.iter_mut().enumerate() {
        if li > 0 {
            let key = |i: usize, at: usize| {
                if upper[i].is_empty() {
                    at as f32
                } else {
                    upper[i].iter().map(|&u| place[u]).sum::<f32>() / upper[i].len() as f32
                }
            };
            let mut keyed: Vec<(f32, usize)> = layer
                .iter()
                .enumerate()
                .map(|(at, &i)| (key(i, at), i))
                .collect();
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
            *layer = keyed.into_iter().map(|k| k.1).collect();
        }
        for (at, &i) in layer.iter().enumerate() {
            place[i] = at as f32;
        }
    }
    layers
}
