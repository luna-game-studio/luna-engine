//! Saving and restoring the contact cache, so warm starting and the body pair cache resume
//! exactly where they were.

use super::ContactConstraintManager;
use crate::body::BodyId;
use crate::constraints::parts::MAX_RESTORED_LAMBDA;
use crate::contact::SubShapeIdPair;
use crate::contact::cache::{
    CachedBodyPair, CachedContactPoint, CachedManifold, INVALID_HANDLE, ManifoldCache,
};
use crate::serialize::fits;
use crate::state::StateRecorderFilter;
use crate::stream::{StreamIn, StreamOut};

fn write_key(out: &mut dyn StreamOut, key: &SubShapeIdPair) {
    out.write(&key.body1);
    out.write(&key.sub_shape_id1);
    out.write(&key.body2);
    out.write(&key.sub_shape_id2);
}

fn read_key(inp: &mut dyn StreamIn) -> SubShapeIdPair {
    let mut key = SubShapeIdPair::default();
    inp.read(&mut key.body1);
    inp.read(&mut key.sub_shape_id1);
    inp.read(&mut key.body2);
    inp.read(&mut key.sub_shape_id2);
    key
}

fn write_manifold(out: &mut dyn StreamOut, m: &CachedManifold) {
    write_key(out, &m.key);
    out.write(&m.num_points);
    out.write(&m.contact_normal);
    out.write(&m.friction_lambda);
    out.write(&m.angular_friction_lambda);
    for p in &m.points[..m.num_points as usize] {
        out.write(&p.position1);
        out.write(&p.position2);
        out.write(&p.non_penetration_lambda);
    }
}

fn read_manifold(inp: &mut dyn StreamIn) -> Option<CachedManifold> {
    let key = read_key(inp);
    let num_points: u32 = inp.read_value();
    if num_points > 4 {
        return None;
    }
    let mut m = CachedManifold {
        key,
        next_with_same_body_pair: INVALID_HANDLE,
        contact_normal: inp.read_value(),
        friction_lambda: inp.read_value(),
        angular_friction_lambda: inp.read_value(),
        persisted: false,
        num_points,
        points: [CachedContactPoint::default(); 4],
    };
    for p in &mut m.points[..num_points as usize] {
        inp.read(&mut p.position1);
        inp.read(&mut p.position2);
        inp.read(&mut p.non_penetration_lambda);
    }
    // The solver builds its axes from the normal.
    let lambda = |l: f32| l.abs() <= MAX_RESTORED_LAMBDA;
    let valid = m.contact_normal.is_normalized()
        && m.friction_lambda.into_iter().all(lambda)
        && lambda(m.angular_friction_lambda)
        && m.points[..num_points as usize]
            .iter()
            .all(|p| fits(p.position1) && fits(p.position2) && lambda(p.non_penetration_lambda));
    (!inp.is_failed() && valid).then_some(m)
}

/// Handles of the manifolds of a body pair.
fn manifolds_of(cache: &ManifoldCache, pair: &CachedBodyPair) -> Vec<u32> {
    let mut out = Vec::new();
    let mut h = pair.first_manifold;
    while h != INVALID_HANDLE {
        out.push(h);
        h = cache.manifolds[h as usize].next_with_same_body_pair;
    }
    out
}

impl ContactConstraintManager {
    /// Writes the contacts of the last step: body pairs (sorted by body ids) with their relative
    /// transform and manifolds (sorted by sub shape ids, with cached impulses), then the contacts
    /// found by continuous collision detection.
    pub(crate) fn save_state(
        &self,
        out: &mut dyn StreamOut,
        filter: Option<&dyn StateRecorderFilter>,
    ) {
        let read = self.read_cache();
        let keep = |a: BodyId, b: BodyId| filter.is_none_or(|f| f.should_save_contact(a, b));
        // A key can repeat in the vector; the lookup finds the entry in use.
        let mut pairs: Vec<_> = (0..read.body_pairs.len() as u32)
            .map(|h| (read.body_pairs[h as usize].key, h))
            .filter(|&(key, h)| keep(key.0, key.1) && read.find_body_pair(key) == Some(h))
            .collect();
        pairs.sort_unstable_by_key(|&(key, _)| key);
        let mut in_pair = vec![false; read.manifolds.len()];
        for pair in &read.body_pairs {
            for m in manifolds_of(read, pair) {
                in_pair[m as usize] = true;
            }
        }

        out.write(&(pairs.len() as u32));
        for ((a, b), h) in pairs {
            let pair = &read.body_pairs[h as usize];
            out.write(&a);
            out.write(&b);
            out.write(&pair.delta_position);
            out.write(&pair.delta_rotation);
            let mut manifolds = manifolds_of(read, pair);
            manifolds.sort_unstable_by_key(|&m| read.manifolds[m as usize].key);
            out.write(&(manifolds.len() as u32));
            for m in manifolds {
                write_manifold(out, &read.manifolds[m as usize]);
            }
        }

        let mut ccd: Vec<_> = read
            .manifolds
            .iter()
            .zip(&in_pair)
            .filter(|(m, in_pair)| !**in_pair && keep(m.key.body1, m.key.body2))
            .map(|(m, _)| m.key)
            .collect();
        ccd.sort_unstable();
        out.write(&(ccd.len() as u32));
        for key in &ccd {
            write_key(out, key);
        }
    }

    /// Drops what restores since the last part added to the cache.
    pub(crate) fn discard_restored_contacts(&mut self) {
        self.caches[self.write].clear();
    }

    /// Reads what [`save_state`](Self::save_state) wrote into the cache. Parts restored one after
    /// another add up; the last part makes the result the cache the next step reads. Returns
    /// false on corrupt data.
    pub(crate) fn restore_state(
        &mut self,
        inp: &mut dyn StreamIn,
        filter: Option<&dyn StateRecorderFilter>,
        last_part: bool,
    ) -> bool {
        let keep = |a: BodyId, b: BodyId| filter.is_none_or(|f| f.should_restore_contact(a, b));
        let write = &mut self.caches[self.write];
        let num_pairs: u32 = inp.read_value();
        for _ in 0..num_pairs {
            let a: BodyId = inp.read_value();
            let b: BodyId = inp.read_value();
            let mut pair = CachedBodyPair {
                key: (a, b),
                delta_position: inp.read_value(),
                delta_rotation: inp.read_value(),
                first_manifold: INVALID_HANDLE,
            };
            let num_manifolds: u32 = inp.read_value();
            let mut manifolds = Vec::new();
            for _ in 0..num_manifolds {
                match read_manifold(inp) {
                    Some(m) => manifolds.push(m),
                    None => return false,
                }
            }
            if inp.is_failed() || !pair.delta_rotation.is_normalized() || !fits(pair.delta_position)
            {
                return false;
            }
            if !keep(a, b) {
                continue;
            }
            // Link the manifolds in the order they were saved.
            for m in manifolds.into_iter().rev() {
                pair.first_manifold = write.create_manifold(CachedManifold {
                    next_with_same_body_pair: pair.first_manifold,
                    ..m
                });
            }
            let handle = write.body_pairs.len() as u32;
            write.body_pairs.push(pair);
            write.reserve_lookups();
            write.index_body_pair(handle);
        }

        let num_ccd: u32 = inp.read_value();
        for _ in 0..num_ccd {
            let key = read_key(inp);
            if inp.is_failed() {
                return false;
            }
            if keep(key.body1, key.body2) {
                write.create_manifold(CachedManifold {
                    key,
                    next_with_same_body_pair: INVALID_HANDLE,
                    contact_normal: Default::default(),
                    friction_lambda: [0.0; 2],
                    angular_friction_lambda: 0.0,
                    persisted: false,
                    num_points: 0,
                    points: Default::default(),
                });
            }
        }

        if last_part {
            self.write ^= 1;
            self.caches[self.write].clear();
        }
        !inp.is_failed()
    }
}
