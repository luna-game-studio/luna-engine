//! Patching the published order list in place when the only change of a frame is a few nodes
//! painted again: their primitives replace their old ones in the order list and in the batch that
//! held them, instead of a walk of every node. Anything else (a node shown, hidden, moved,
//! restyled into another batch, a subpixel glyph, a transform of its own) walks as before.

use super::*;

/// More painted nodes than this walk: the walk is then cheaper than searching the order list.
const MOST: usize = 16;

/// A painted node's run before it was painted again.
pub(super) struct Before {
    e: Entity,
    root: Entity,
    prims: u32,
    count: u32,
    xforms: u32,
    customs: Vec<[f32; 6]>,
    /// Its transform entries, which the walk wrote.
    entries: Vec<UiXform>,
}

/// What the nodes in `drawn` were before painting, when a patch may replace the walk.
pub(super) fn before(d: &Draw, drawn: &BTreeSet<Entity>, walk: bool) -> Option<Vec<Before>> {
    if walk || drawn.is_empty() || drawn.len() > MOST {
        return None;
    }
    drawn
        .iter()
        .map(|&e| {
            let run = d.runs.get(&e).filter(|r| r.count > 0)?;
            let pool = d.pools.get(&run.root)?;
            let lcd = (run.prims..run.prims + run.count).any(|i| is_lcd(&pool.prims[i as usize]));
            let x = run.xforms as usize..run.xforms as usize + run.customs.len() + 1;
            (!lcd).then(|| Before {
                e,
                root: run.root,
                prims: run.prims,
                count: run.count,
                xforms: run.xforms,
                customs: run.customs.clone(),
                entries: pool.xforms[x].to_vec(),
            })
        })
        .collect()
}

fn is_lcd(p: &UiPrim) -> bool {
    p.kind_flags & 0xff == PrimKind::GlyphLcd as u32
}

/// Puts the painted nodes' new primitives where their old ones were in the order lists and
/// publishes; false when a walk is needed (then what it changed is rebuilt by the walk).
pub(super) fn apply(d: &mut Draw, registry: &mut Registry, before: Option<Vec<Before>>) -> bool {
    let Some(before) = before else {
        return false;
    };
    for b in before {
        if !replace(d, b) {
            return false;
        }
    }
    let roots: Vec<(Entity, i32)> = d
        .published
        .iter()
        .map(|&r| (r, registry.get::<UiRoot>(r).map_or(0, |u| u.layer)))
        .collect();
    d.publish(registry, &roots, false);
    true
}

fn replace(d: &mut Draw, b: Before) -> bool {
    let Some(run) = d.runs.get(&b.e) else {
        return false;
    };
    if run.count == 0 || run.root != b.root || run.customs != b.customs {
        return false;
    }
    let Some(pool) = d.pools.get_mut(&b.root) else {
        return false;
    };
    let new = run.prims..run.prims + run.count;
    if new.clone().any(|i| is_lcd(&pool.prims[i as usize])) {
        return false;
    }
    let old = b.prims..b.prims + b.count;
    let Some(at) = pool.order.iter().position(|&i| i == b.prims) else {
        return false;
    };
    let end = at + b.count as usize;
    if !pool
        .order
        .get(at..end)
        .is_some_and(|s| s.iter().copied().eq(old))
    {
        return false;
    }
    let held = pool.batches.iter().position(|x| {
        let (first, count) = (x.first as usize, x.count as usize);
        first <= at && end <= first + count
    });
    let Some(k) = held else {
        return false;
    };
    let mut textures = pool.batches[k].textures;
    for i in new.clone() {
        let t = pool.prims[i as usize].texture;
        if t == UI_NO_TEXTURE || textures.contains(&t) {
            continue;
        }
        match textures.iter().position(|&s| s == UI_NO_TEXTURE) {
            Some(s) => textures[s] = t,
            None => return false,
        }
    }
    let delta = run.count as i64 - b.count as i64;
    let retextured = pool.batches[k].textures != textures;
    if delta != 0 || run.prims != b.prims {
        pool.order.splice(at..end, new);
        pool.change(ui_buffer::ORDER, 0..pool.order.len() as u32);
    }
    if delta != 0 || retextured {
        pool.batches[k].textures = textures;
        pool.batches[k].count = (pool.batches[k].count as i64 + delta) as u32;
        for later in &mut pool.batches[k + 1..] {
            later.first = (later.first as i64 + delta) as u32;
        }
        pool.change(ui_buffer::BATCHES, 0..pool.batches.len() as u32);
    }
    if run.xforms != b.xforms {
        let x = run.xforms as usize;
        pool.xforms[x..x + b.entries.len()].copy_from_slice(&b.entries);
        pool.change(
            ui_buffer::XFORMS,
            run.xforms..run.xforms + b.entries.len() as u32,
        );
    }
    d.primitives = (d.primitives as i64 + delta) as u32;
    true
}
