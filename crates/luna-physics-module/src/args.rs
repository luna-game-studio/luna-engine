//! Reading settings objects of the advanced capabilities: typed fields with defaults, and an
//! error for every key nobody asked for (a typo would otherwise be ignored silently).

use std::cell::RefCell;
use std::collections::BTreeSet;

use luna_physics::math::{Quat, RVec3, Vec3A, to_rvec3};
use serde_json::{Map, Value};

static EMPTY: std::sync::LazyLock<Map<String, Value>> = std::sync::LazyLock::new(Map::new);

/// The fields of one JSON object, named `what` in error messages.
pub(crate) struct Fields<'a> {
    map: &'a Map<String, Value>,
    what: String,
    used: RefCell<BTreeSet<String>>,
}

impl<'a> Fields<'a> {
    /// `v` must be an object; absent (`None` or null) reads as an empty one.
    pub fn new(v: Option<&'a Value>, what: impl Into<String>) -> Result<Self, String> {
        let what = what.into();
        let map = match v {
            None | Some(Value::Null) => &*EMPTY,
            Some(Value::Object(m)) => m,
            Some(_) => return Err(format!("`{what}` must be an object")),
        };
        Ok(Fields {
            map,
            what,
            used: RefCell::new(BTreeSet::new()),
        })
    }

    fn name(&self, key: &str) -> String {
        if self.what.is_empty() {
            key.to_string()
        } else {
            format!("{}.{key}", self.what)
        }
    }

    pub fn get(&self, key: &str) -> Option<&'a Value> {
        self.used.borrow_mut().insert(key.to_string());
        self.map.get(key).filter(|v| !v.is_null())
    }

    pub fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// The nested object `key`.
    pub fn object(&self, key: &str) -> Result<Fields<'a>, String> {
        Fields::new(self.get(key), self.name(key))
    }

    pub fn f32(&self, key: &str, default: f32) -> Result<f32, String> {
        match self.get(key) {
            None => Ok(default),
            Some(v) => num(v).ok_or_else(|| format!("`{}` must be a number", self.name(key))),
        }
    }

    /// A number in `min..=max`.
    pub fn f32_in(&self, key: &str, default: f32, min: f32, max: f32) -> Result<f32, String> {
        let v = self.f32(key, default)?;
        if !(min..=max).contains(&v) {
            return Err(format!("`{}` must be in {min}..={max}", self.name(key)));
        }
        Ok(v)
    }

    pub fn u32(&self, key: &str, default: u32) -> Result<u32, String> {
        match self.get(key) {
            None => Ok(default),
            Some(v) => v
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| format!("`{}` must be an integer >= 0", self.name(key))),
        }
    }

    pub fn bool(&self, key: &str, default: bool) -> Result<bool, String> {
        match self.get(key) {
            None => Ok(default),
            Some(v) => v
                .as_bool()
                .ok_or_else(|| format!("`{}` must be true or false", self.name(key))),
        }
    }

    pub fn str(&self, key: &str) -> Result<Option<&'a str>, String> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => v
                .as_str()
                .map(Some)
                .ok_or_else(|| format!("`{}` must be a string", self.name(key))),
        }
    }

    pub fn floats<const N: usize>(&self, key: &str, default: [f32; N]) -> Result<[f32; N], String> {
        match self.get(key) {
            None => Ok(default),
            Some(v) => floats(v)
                .ok_or_else(|| format!("`{}` must be an array of {N} numbers", self.name(key))),
        }
    }

    pub fn vec3(&self, key: &str, default: Vec3A) -> Result<Vec3A, String> {
        Ok(Vec3A::from_array(self.floats(key, default.to_array())?))
    }

    pub fn rvec3(&self, key: &str, default: RVec3) -> Result<RVec3, String> {
        let d = luna_physics::math::to_vec3a(default);
        Ok(to_rvec3(self.vec3(key, d)?))
    }

    /// A direction: nonzero, normalized.
    pub fn axis(&self, key: &str, default: Vec3A) -> Result<Vec3A, String> {
        self.vec3(key, default)?
            .try_normalize()
            .ok_or_else(|| format!("`{}` must be a nonzero vector", self.name(key)))
    }

    /// A quaternion `[x, y, z, w]`, normalized.
    pub fn quat(&self, key: &str, default: Quat) -> Result<Quat, String> {
        let q = Quat::from_array(self.floats(key, default.to_array())?);
        if q.length_squared() < 1.0e-12 {
            return Err(format!(
                "`{}` must be a nonzero quaternion [x, y, z, w]",
                self.name(key)
            ));
        }
        Ok(q.normalize())
    }

    /// One of `options` by name.
    pub fn choice<T: Copy>(
        &self,
        key: &str,
        default: T,
        options: &[(&str, T)],
    ) -> Result<T, String> {
        let Some(name) = self.str(key)? else {
            return Ok(default);
        };
        options
            .iter()
            .find(|(n, _)| *n == name)
            .map(|&(_, t)| t)
            .ok_or_else(|| {
                let names: Vec<&str> = options.iter().map(|(n, _)| *n).collect();
                format!("`{}` must be one of {}", self.name(key), names.join(", "))
            })
    }

    /// Fails for a key none of the getters asked for.
    pub fn finish(self) -> Result<(), String> {
        let used = self.used.borrow();
        match self.map.keys().find(|k| !used.contains(k.as_str())) {
            None => Ok(()),
            Some(k) => {
                let known: Vec<&str> = used.iter().map(String::as_str).collect();
                Err(format!(
                    "unknown field `{}` (known: {})",
                    self.name(k),
                    known.join(", ")
                ))
            }
        }
    }
}

/// A capability of the advanced physics groups (`physics.<group>.<verb>`), documented in the
/// design doc's advanced feature section.
pub(crate) fn desc(
    id: &str,
    effects: luna_app::Effects,
    title: &str,
    summary: &str,
    description: &str,
    keywords: &[&str],
) -> luna_app::CapabilityDesc {
    let mut k = vec!["physics".to_string()];
    k.extend(keywords.iter().map(|s| s.to_string()));
    luna_app::CapabilityDesc {
        title: title.into(),
        summary: summary.into(),
        description: description.into(),
        keywords: k,
        docs: vec!["doc:design/physics.md#implementation-notes-advanced-feature-exposure".into()],
        ..luna_app::CapabilityDesc::new(id, effects)
    }
}

/// `args[key]` as an entity id.
pub(crate) fn entity(args: &Value, key: &str) -> Result<luna_ecs::Entity, luna_app::CapError> {
    args.get(key)
        .and_then(Value::as_u64)
        .and_then(luna_ecs::Entity::from_bits)
        .ok_or_else(|| luna_app::CapError::InvalidArgs(format!("`{key}` must be an entity id")))
}

pub(crate) fn invalid(e: String) -> luna_app::CapError {
    luna_app::CapError::InvalidArgs(e)
}

pub(crate) fn num(v: &Value) -> Option<f32> {
    v.as_f64().filter(|f| f.is_finite()).map(|f| f as f32)
}

pub(crate) fn floats<const N: usize>(v: &Value) -> Option<[f32; N]> {
    let items = v.as_array().filter(|a| a.len() == N)?;
    let mut out = [0.0; N];
    for (o, i) in out.iter_mut().zip(items) {
        *o = num(i)?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fields_read_defaults_and_reject_unknown_keys() {
        let v = json!({"a": 2.5, "dir": [0.0, 2.0, 0.0], "typo": 1});
        let f = Fields::new(Some(&v), "hinge").unwrap();
        assert_eq!(f.f32("a", 0.0).unwrap(), 2.5);
        assert_eq!(f.f32("b", 7.0).unwrap(), 7.0);
        assert_eq!(f.axis("dir", Vec3A::X).unwrap(), Vec3A::Y);
        let e = f.finish().unwrap_err();
        assert!(e.contains("hinge.typo"), "{e}");
    }

    #[test]
    fn fields_report_the_path_of_a_bad_value() {
        let v = json!({"motor": {"state": "fast"}});
        let f = Fields::new(Some(&v), "").unwrap();
        let m = f.object("motor").unwrap();
        let e = m
            .choice("state", 0, &[("off", 0), ("velocity", 1)])
            .unwrap_err();
        assert!(
            e.contains("motor.state") && e.contains("off, velocity"),
            "{e}"
        );
    }
}
