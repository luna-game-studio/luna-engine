//! Binary serialization of shapes, materials, group filters and creation settings.
//!
//! Objects shared through `Arc`s (shapes, materials, group filters, soft body shared settings)
//! are written once: an [`ObjectToIdMap`] gives each one an id on save, and the restore side
//! rebuilds the same sharing from an [`IdToObjectMap`]. Polymorphic objects are written with a
//! type name and restored through a registry (`register_*_type`), so applications can add their
//! own materials, group filters, paths, vehicle controllers and constraints. The format is little endian and only meant to be
//! read by the same version of this crate.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, LazyLock, RwLock};

use crate::constraints::{
    HermitePoint, PathConstraintPath, PathConstraintPathHermite, UserConstraintSettings,
};
use crate::layers::{GroupFilter, GroupFilterTable};
use crate::material::{MaterialRef, PhysicsMaterial, PhysicsMaterialSimple, default_material};
use crate::math::{LARGE_FLOAT, Mat3A, Quat, Vec3A};
use crate::stream::{StreamIn, StreamOut};
use crate::vehicle::{
    MotorcycleControllerSettings, TrackedVehicleControllerSettings, VehicleControllerSettings,
    WheeledVehicleControllerSettings,
};

/// Why restoring failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreError(pub String);

impl RestoreError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for RestoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RestoreError {}

/// Id written for a missing object.
pub const NULL_ID: u32 = u32::MAX;

/// Ids of the objects written so far (by identity). Keeps them alive, so an address cannot be
/// reused by another object while the map exists.
pub struct ObjectToIdMap<T: ?Sized> {
    ids: HashMap<usize, u32>,
    objects: Vec<Arc<T>>,
}

impl<T: ?Sized> Default for ObjectToIdMap<T> {
    fn default() -> Self {
        Self {
            ids: HashMap::new(),
            objects: Vec::new(),
        }
    }
}

impl<T: ?Sized> fmt::Debug for ObjectToIdMap<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ObjectToIdMap({} objects)", self.objects.len())
    }
}

impl<T: ?Sized> ObjectToIdMap<T> {
    pub fn new() -> Self {
        Self::default()
    }

    fn key(object: &Arc<T>) -> usize {
        Arc::as_ptr(object) as *const () as usize
    }

    pub fn get(&self, object: &Arc<T>) -> Option<u32> {
        self.ids.get(&Self::key(object)).copied()
    }

    /// Gives `object` the next id.
    pub fn insert(&mut self, object: &Arc<T>) -> u32 {
        let id = self.objects.len() as u32;
        self.ids.insert(Self::key(object), id);
        self.objects.push(object.clone());
        id
    }

    pub fn len(&self) -> usize {
        self.objects.len()
    }

    pub fn is_empty(&self) -> bool {
        self.objects.is_empty()
    }
}

/// Objects by id, filled while restoring.
pub type IdToObjectMap<T> = Vec<Arc<T>>;

/// Writes the id of `object` ([`NULL_ID`] for none). An object seen for the first time gets the
/// next id and `save` writes it after the id.
pub fn save_object_reference<T: ?Sized>(
    out: &mut dyn StreamOut,
    object: Option<&Arc<T>>,
    map: &mut ObjectToIdMap<T>,
    save: impl FnOnce(&T, &mut dyn StreamOut),
) {
    match object {
        None => out.write(&NULL_ID),
        Some(o) => match map.get(o) {
            Some(id) => out.write(&id),
            None => {
                out.write(&map.insert(o));
                save(o, out);
            }
        },
    }
}

/// Reads what [`save_object_reference`] wrote: `None`, an object restored before, or a new one
/// that `restore` reads.
pub fn restore_object_reference<T: ?Sized>(
    inp: &mut dyn StreamIn,
    map: &mut IdToObjectMap<T>,
    restore: impl FnOnce(&mut dyn StreamIn) -> Result<Arc<T>, RestoreError>,
) -> Result<Option<Arc<T>>, RestoreError> {
    let id: u32 = inp.read_value();
    if inp.is_failed() {
        return Err(RestoreError::new("Failed to read object id"));
    }
    if id == NULL_ID {
        return Ok(None);
    }
    if let Some(o) = map.get(id as usize) {
        return Ok(Some(o.clone()));
    }
    if id as usize != map.len() {
        return Err(RestoreError::new("Invalid object id"));
    }
    let o = restore(inp)?;
    map.push(o.clone());
    Ok(Some(o))
}

/// Reads an object written by its `save_binary_state`.
pub type RestoreFn<T> = fn(&mut dyn StreamIn) -> Result<Arc<T>, RestoreError>;

/// Reads an object of the type it is registered for.
type RegisteredFn<O> = fn(&mut dyn StreamIn) -> Result<O, RestoreError>;

/// Restore functions (returning `O`) by type name.
struct Registry<O: 'static> {
    map: LazyLock<RwLock<HashMap<&'static str, RegisteredFn<O>>>>,
}

impl<O: 'static> Registry<O> {
    fn register(
        &self,
        name: &'static str,
        restore: fn(&mut dyn StreamIn) -> Result<O, RestoreError>,
    ) {
        self.map.write().unwrap().insert(name, restore);
    }

    fn save(&self, name: &str, out: &mut dyn StreamOut, save: impl FnOnce(&mut dyn StreamOut)) {
        out.write(&name.to_owned());
        save(out);
    }

    fn restore(&self, kind: &str, inp: &mut dyn StreamIn) -> Result<O, RestoreError> {
        let name: String = inp.read_value();
        if inp.is_failed() {
            return Err(RestoreError::new(format!("Failed to read {kind} type")));
        }
        let restore = *self
            .map
            .read()
            .unwrap()
            .get(name.as_str())
            .ok_or_else(|| RestoreError::new(format!("Unknown {kind} type {name}")))?;
        let o = restore(inp)?;
        if inp.is_failed() {
            return Err(RestoreError::new(format!("Failed to restore {kind}")));
        }
        Ok(o)
    }
}

static MATERIALS: Registry<Arc<dyn PhysicsMaterial>> = Registry {
    map: LazyLock::new(|| {
        let mut m = HashMap::new();
        m.insert(
            std::any::type_name::<PhysicsMaterialSimple>(),
            restore_material_simple as RestoreFn<dyn PhysicsMaterial>,
        );
        RwLock::new(m)
    }),
};

static GROUP_FILTERS: Registry<Arc<dyn GroupFilter>> = Registry {
    map: LazyLock::new(|| {
        let mut m = HashMap::new();
        m.insert(
            std::any::type_name::<GroupFilterTable>(),
            GroupFilterTable::restore_binary_state as RestoreFn<dyn GroupFilter>,
        );
        RwLock::new(m)
    }),
};

static PATHS: Registry<Arc<dyn PathConstraintPath>> = Registry {
    map: LazyLock::new(|| {
        let mut m = HashMap::new();
        m.insert(
            std::any::type_name::<PathConstraintPathHermite>(),
            restore_path_hermite as RestoreFn<dyn PathConstraintPath>,
        );
        RwLock::new(m)
    }),
};

static VEHICLE_CONTROLLERS: Registry<Arc<dyn VehicleControllerSettings>> = Registry {
    map: LazyLock::new(|| {
        use crate::vehicle::serialize::restore_controller;
        let mut m = HashMap::new();
        m.insert(
            std::any::type_name::<WheeledVehicleControllerSettings>(),
            restore_controller::<WheeledVehicleControllerSettings> as RestoreFn<_>,
        );
        m.insert(
            std::any::type_name::<MotorcycleControllerSettings>(),
            restore_controller::<MotorcycleControllerSettings>,
        );
        m.insert(
            std::any::type_name::<TrackedVehicleControllerSettings>(),
            restore_controller::<TrackedVehicleControllerSettings>,
        );
        RwLock::new(m)
    }),
};

static CONSTRAINTS: Registry<Box<dyn UserConstraintSettings>> = Registry {
    map: LazyLock::new(|| RwLock::new(HashMap::new())),
};

fn restore_material_simple(inp: &mut dyn StreamIn) -> Result<MaterialRef, RestoreError> {
    let debug_name: String = inp.read_value();
    let debug_color: [u8; 4] = inp.read_value();
    Ok(Arc::new(PhysicsMaterialSimple::new(
        debug_name,
        debug_color,
    )))
}

fn restore_path_hermite(
    inp: &mut dyn StreamIn,
) -> Result<Arc<dyn PathConstraintPath>, RestoreError> {
    let mut path = PathConstraintPathHermite::new();
    let len: u32 = inp.read_value();
    for _ in 0..len {
        let [position, tangent, normal]: [Vec3A; 3] = inp.read_value();
        if inp.is_failed() {
            break;
        }
        path.add_point(position, tangent, normal);
    }
    let looping: bool = inp.read_value();
    path.set_is_looping(looping);
    check(
        inp.is_failed() || is_valid_hermite_path(path.points(), looping),
        "path",
    )?;
    Ok(Arc::new(path))
}

/// True when a path through `points` can be evaluated: at least two points that fit the world,
/// tangents and normals that can be normalized, and distinct ends when it loops.
pub(crate) fn is_valid_hermite_path(points: &[HermitePoint], looping: bool) -> bool {
    let usable = |v: Vec3A| v.is_finite() && v.length_squared() > 1.0e-12;
    points.len() >= 2
        && points
            .iter()
            .all(|p| fits(p.position) && usable(p.tangent) && usable(p.normal))
        && !(looping && points.first().map(|p| p.position) == points.last().map(|p| p.position))
}

/// Registers the restore function of material type `M` (whose `save_binary_state` wrote the data).
pub fn register_material_type<M: PhysicsMaterial>(restore: RestoreFn<dyn PhysicsMaterial>) {
    MATERIALS.register(std::any::type_name::<M>(), restore);
}

/// Registers the restore function of group filter type `F`.
pub fn register_group_filter_type<F: GroupFilter + 'static>(restore: RestoreFn<dyn GroupFilter>) {
    GROUP_FILTERS.register(std::any::type_name::<F>(), restore);
}

/// Registers the restore function of path type `P`.
pub fn register_path_type<P: PathConstraintPath + 'static>(
    restore: RestoreFn<dyn PathConstraintPath>,
) {
    PATHS.register(std::any::type_name::<P>(), restore);
}

/// Reads settings of a user constraint written by its `save_binary_state`.
pub type RestoreConstraintFn =
    fn(&mut dyn StreamIn) -> Result<Box<dyn UserConstraintSettings>, RestoreError>;

/// Registers the restore function of user constraint settings type `C`. The shared constraint
/// settings are restored after it.
pub fn register_constraint_type<C: UserConstraintSettings>(restore: RestoreConstraintFn) {
    CONSTRAINTS.register(std::any::type_name::<C>(), restore);
}

/// Writes user constraint settings: their type name, then their data.
pub(crate) fn save_user_constraint(settings: &dyn UserConstraintSettings, out: &mut dyn StreamOut) {
    CONSTRAINTS.save(settings.type_name(), out, |out| {
        settings.save_binary_state(out)
    });
}

pub(crate) fn restore_user_constraint(
    inp: &mut dyn StreamIn,
) -> Result<Box<dyn UserConstraintSettings>, RestoreError> {
    CONSTRAINTS.restore("constraint", inp)
}

/// Registers the restore function of vehicle controller settings type `C`.
pub fn register_vehicle_controller_type<C: VehicleControllerSettings>(
    restore: RestoreFn<dyn VehicleControllerSettings>,
) {
    VEHICLE_CONTROLLERS.register(std::any::type_name::<C>(), restore);
}

/// Writes vehicle controller settings: their type name, then their data.
pub fn save_vehicle_controller(settings: &dyn VehicleControllerSettings, out: &mut dyn StreamOut) {
    VEHICLE_CONTROLLERS.save(settings.type_name(), out, |out| {
        settings.save_binary_state(out)
    });
}

pub fn restore_vehicle_controller(
    inp: &mut dyn StreamIn,
) -> Result<Arc<dyn VehicleControllerSettings>, RestoreError> {
    VEHICLE_CONTROLLERS.restore("vehicle controller", inp)
}

/// Writes a material: its type name, then its data.
pub fn save_material(material: &dyn PhysicsMaterial, out: &mut dyn StreamOut) {
    MATERIALS.save(material.type_name(), out, |out| {
        material.save_binary_state(out)
    });
}

/// Reads a material written by [`save_material`].
pub fn restore_material(inp: &mut dyn StreamIn) -> Result<MaterialRef, RestoreError> {
    MATERIALS.restore("material", inp)
}

pub fn save_group_filter(filter: &dyn GroupFilter, out: &mut dyn StreamOut) {
    GROUP_FILTERS.save(filter.type_name(), out, |out| filter.save_binary_state(out));
}

pub fn restore_group_filter(inp: &mut dyn StreamIn) -> Result<Arc<dyn GroupFilter>, RestoreError> {
    GROUP_FILTERS.restore("group filter", inp)
}

pub fn save_path(path: &dyn PathConstraintPath, out: &mut dyn StreamOut) {
    PATHS.save(path.type_name(), out, |out| path.save_binary_state(out));
}

pub fn restore_path(inp: &mut dyn StreamIn) -> Result<Arc<dyn PathConstraintPath>, RestoreError> {
    PATHS.restore("path", inp)
}

pub type MaterialToIdMap = ObjectToIdMap<dyn PhysicsMaterial>;
pub type IdToMaterialMap = IdToObjectMap<dyn PhysicsMaterial>;
pub type GroupFilterToIdMap = ObjectToIdMap<dyn GroupFilter>;
pub type IdToGroupFilterMap = IdToObjectMap<dyn GroupFilter>;

/// Writes a material reference; the shared default material is written as none.
pub fn save_material_reference(
    out: &mut dyn StreamOut,
    material: Option<&MaterialRef>,
    map: &mut MaterialToIdMap,
) {
    let material = material.filter(|m| !Arc::ptr_eq(m, default_material()));
    save_object_reference(out, material, map, |m, out| save_material(m, out));
}

pub fn restore_material_reference(
    inp: &mut dyn StreamIn,
    map: &mut IdToMaterialMap,
) -> Result<Option<MaterialRef>, RestoreError> {
    restore_object_reference(inp, map, restore_material)
}

/// Writes a list of materials (a length, then a reference per material).
pub fn save_material_list(
    out: &mut dyn StreamOut,
    materials: &[Option<MaterialRef>],
    map: &mut MaterialToIdMap,
) {
    out.write(&(materials.len() as u32));
    for m in materials {
        save_material_reference(out, m.as_ref(), map);
    }
}

pub fn restore_material_list(
    inp: &mut dyn StreamIn,
    map: &mut IdToMaterialMap,
) -> Result<Vec<Option<MaterialRef>>, RestoreError> {
    let len: u32 = inp.read_value();
    if inp.is_failed() {
        return Err(RestoreError::new("Failed to read stream"));
    }
    // No reservation: a corrupt length fails on the first missing reference.
    (0..len)
        .map(|_| restore_material_reference(inp, map))
        .collect()
}

pub fn save_group_filter_reference(
    out: &mut dyn StreamOut,
    filter: Option<&Arc<dyn GroupFilter>>,
    map: &mut GroupFilterToIdMap,
) {
    save_object_reference(out, filter, map, |f, out| save_group_filter(f, out));
}

pub fn restore_group_filter_reference(
    inp: &mut dyn StreamIn,
    map: &mut IdToGroupFilterMap,
) -> Result<Option<Arc<dyn GroupFilter>>, RestoreError> {
    restore_object_reference(inp, map, restore_group_filter)
}

/// Writes a length and the bytes.
pub(crate) fn write_bytes(out: &mut dyn StreamOut, bytes: &[u8]) {
    out.write(&(bytes.len() as u32));
    out.write_bytes(bytes);
}

/// Reads a buffer written by `write_bytes` in chunks, so a corrupt length fails instead of
/// allocating.
pub(crate) fn read_bytes(inp: &mut dyn StreamIn) -> Vec<u8> {
    let len: u32 = inp.read_value();
    let mut v = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut left = len as usize;
    while left > 0 && !inp.is_failed() {
        let n = left.min(chunk.len());
        inp.read_bytes(&mut chunk[..n]);
        v.extend_from_slice(&chunk[..n]);
        left -= n;
    }
    v
}

/// Largest coordinate a restored position, shape bound or center of mass may have, so a body
/// made from them still fits the broadphase.
pub(crate) const MAX_RESTORED_EXTENT: f32 = LARGE_FLOAT / 16.0;

/// True when `v` is finite and within [`MAX_RESTORED_EXTENT`].
pub(crate) fn fits(v: Vec3A) -> bool {
    v.is_finite() && v.abs().max_element() <= MAX_RESTORED_EXTENT
}

/// A unit quaternion to the precision the solver asserts of the axes it rotates.
pub(crate) fn is_valid_rotation(q: Quat) -> bool {
    (q.length_squared() - 1.0).abs() <= 1.0e-5
}

/// True when a body can move with this inertia: it is finite, and when a body would invert it
/// (it is not singular), the single precision inverse is accurate. An inaccurate inverse, as
/// from a center of mass far outside the shape, makes velocities blow up.
pub(crate) fn is_usable_inertia(inertia: &Mat3A) -> bool {
    if !inertia.is_finite() {
        return false;
    }
    let det = inertia.determinant();
    if !det.is_finite() || det == 0.0 {
        return true;
    }
    // The product in double precision measures the inverse, not the rounding of the product.
    let to_f64 = |m: Mat3A| glam::DMat3::from_cols_array(&m.to_cols_array().map(f64::from));
    let error = to_f64(*inertia) * to_f64(inertia.inverse()) - glam::DMat3::IDENTITY;
    error.is_finite() && error.abs().to_cols_array().iter().all(|e| *e <= 1.0e-3)
}

/// True when `x` is finite and at least `min`.
pub(crate) fn at_least(x: f32, min: f32) -> bool {
    x.is_finite() && x >= min
}

/// `Ok` when `valid`, otherwise an error naming `what`.
pub(crate) fn check(valid: bool, what: &str) -> Result<(), RestoreError> {
    if valid {
        Ok(())
    } else {
        Err(RestoreError::new(format!("Invalid {what}")))
    }
}

/// The enum value with index `v` in `all`.
pub(crate) fn enum_from<T: Copy>(v: u8, all: &[T], what: &str) -> Result<T, RestoreError> {
    all.get(v as usize)
        .copied()
        .ok_or_else(|| RestoreError::new(format!("Invalid {what}")))
}

#[cfg(test)]
mod tests;
