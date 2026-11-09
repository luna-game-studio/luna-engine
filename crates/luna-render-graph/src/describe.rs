//! JSON view of a compiled graph, for tools and agents.

use crate::*;
use serde_json::{Value, json};

impl CompiledGraph<'_> {
    /// Passes (in execution order, culled ones flagged) with their uses and barriers, resources
    /// with their lifetimes, and the final barriers. States are RHI `ResourceState` debug names.
    pub fn describe(&self) -> Value {
        let s = &self.s;
        let name = |p: usize| s.passes[p].name.to_string();
        let resources: Vec<Value> = s
            .resources
            .iter()
            .zip(&s.lifetimes)
            .map(|(r, life)| {
                let mut v = json!({
                    "name": r.name.to_string(),
                    "imported": r.import.is_some(),
                    "lifetime": life.map(|(first, last)| [name(first), name(last)]),
                });
                match r.desc {
                    Desc::Buffer(d) => {
                        v["type"] = "buffer".into();
                        v["size"] = d.size.into();
                        v["usage"] = format!("{:?}", d.usage).into();
                    }
                    Desc::Texture(d) => {
                        v["type"] = "texture".into();
                        v["format"] = format!("{:?}", d.format).into();
                        v["size"] = json!([d.width, d.height, d.depth_or_layers]);
                        v["mips"] = d.mip_count.into();
                        v["usage"] = format!("{:?}", d.usage).into();
                    }
                }
                if let Some(i) = &r.import {
                    v["initial"] = format!("{:?}", i.initial).into();
                    v["final"] = format!("{:?}", i.final_state).into();
                }
                v
            })
            .collect();

        let passes: Vec<Value> = s
            .passes
            .iter()
            .map(|pass| {
                let uses: Vec<Value> = s.uses[pass.uses.clone()]
                    .iter()
                    .map(|u| {
                        let mut v = json!({
                            "resource": s.resources[u.res].name.to_string(),
                            "state": format!("{:?}", u.state),
                            "write": u.write,
                        });
                        self.add_range(&mut v, u.res, u.range);
                        v
                    })
                    .collect();
                json!({
                    "name": pass.name.to_string(),
                    "kind": format!("{:?}", pass.kind),
                    "culled": !pass.live,
                    "side_effect": pass.side_effect,
                    "uses": uses,
                    "barriers": self.barriers_json(&s.barriers[pass.barriers.clone()]),
                })
            })
            .collect();

        json!({
            "passes": passes,
            "resources": resources,
            "final_barriers": self.barriers_json(&s.barriers[s.final_barriers.clone()]),
        })
    }

    fn barriers_json(&self, barriers: &[Barrier]) -> Vec<Value> {
        barriers
            .iter()
            .map(|b| {
                let mut v = json!({
                    "resource": self.s.resources[b.res].name.to_string(),
                    "before": format!("{:?}", b.before),
                    "after": format!("{:?}", b.after),
                });
                self.add_range(&mut v, b.res, b.range);
                v
            })
            .collect()
    }

    /// Textures get `mips` and `layers` as `[first, count]`; buffers are tracked whole.
    fn add_range(&self, v: &mut Value, res: usize, range: TextureRange) {
        if let Desc::Texture(_) = self.s.resources[res].desc {
            v["mips"] = json!([range.base_mip, range.mip_count]);
            v["layers"] = json!([range.base_layer, range.layer_count]);
        }
    }
}
