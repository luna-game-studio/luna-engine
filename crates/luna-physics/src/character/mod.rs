//! Character controllers.
//!
//! - [`CharacterVirtual`] is not a body: it moves by collide and slide against the world, walks
//!   stairs, sticks to the floor, rides moving platforms and pushes dynamic bodies. The
//!   application updates it, usually after the world update.
//! - [`Character`] is a dynamic body that does not rotate; `post_simulation` finds its ground.
//!
//! Both share [`CharacterBase`] (up axis, max slope, supporting volume, ground state), which
//! they deref to.

mod base;
mod contact;
mod rigid;
mod virtual_character;

#[cfg(test)]
mod tests;

pub use base::{CharacterBase, CharacterBaseSettings, GroundState};
pub use contact::{
    CharacterCollector, CharacterContact, CharacterContactKey, CharacterContactListener,
    CharacterContactSettings, CharacterId, CharacterVsCharacterCollision,
    CharacterVsCharacterCollisionSimple,
};
pub use rigid::{Character, CharacterSettings};
pub use virtual_character::{
    CharacterVirtual, CharacterVirtualSettings, CollideWith, ExtendedUpdateSettings, LayerFilters,
};
