use std::any::Any;
use std::fmt::Debug;
use std::sync::{Arc, OnceLock};

/// Surface material attached to convex shapes, mesh triangles and height field cells.
///
/// The engine only carries materials through queries and contact callbacks; per-material
/// friction/restitution belong to application implementations of this trait (downcast through `Any`).
pub trait PhysicsMaterial: Any + Send + Sync + Debug {
    fn debug_name(&self) -> &str {
        "Unknown"
    }

    /// RGBA color used for debug drawing.
    fn debug_color(&self) -> [u8; 4] {
        GREY
    }

    /// Name the restore function is registered under (see `serialize`).
    fn type_name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }

    /// Writes the data the registered restore function reads back. Nothing by default.
    fn save_binary_state(&self, _out: &mut dyn crate::stream::StreamOut) {}
}

/// Shared material handle.
pub type MaterialRef = Arc<dyn PhysicsMaterial>;

const GREY: [u8; 4] = [128, 128, 128, 255];

/// Material with only a debug name and color.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhysicsMaterialSimple {
    pub debug_name: String,
    pub debug_color: [u8; 4],
}

impl PhysicsMaterialSimple {
    pub fn new(debug_name: impl Into<String>, debug_color: [u8; 4]) -> Self {
        Self {
            debug_name: debug_name.into(),
            debug_color,
        }
    }
}

impl PhysicsMaterial for PhysicsMaterialSimple {
    fn debug_name(&self) -> &str {
        &self.debug_name
    }
    fn debug_color(&self) -> [u8; 4] {
        self.debug_color
    }

    fn save_binary_state(&self, out: &mut dyn crate::stream::StreamOut) {
        out.write(&self.debug_name);
        out.write(&self.debug_color);
    }
}

/// The material used when a shape has none ("Default", grey). Always the same `Arc`.
pub fn default_material() -> &'static MaterialRef {
    static DEFAULT: OnceLock<MaterialRef> = OnceLock::new();
    DEFAULT.get_or_init(|| Arc::new(PhysicsMaterialSimple::new("Default", GREY)))
}

/// Resolves an optional material to the default one.
pub fn material_or_default(material: &Option<MaterialRef>) -> &MaterialRef {
    material.as_ref().unwrap_or_else(|| default_material())
}
