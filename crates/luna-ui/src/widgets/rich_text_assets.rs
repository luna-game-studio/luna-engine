//! Images and fonts rich text names by asset path: the `luna.assets` entity whose GUID hashes
//! the path, once imported. An image is the asset's `luna-renderer::Texture`, copied into a
//! `UiTexture` on the same entity (UI drawing reads only those); a font is the asset's
//! `UiFont`. Labels follow their assets: images whose texture is imported again take its new
//! size, and a label whose text named a missing asset parses it again once that is imported.

use std::cell::RefCell;
use std::collections::HashMap;

use luna_ecs::{ChangeCursor, Entity, World};
use luna_renderer::Texture;
use luna_scene::{Asset, Guid, asset_guid};
use luna_text::rich::RichDoc;

use crate::draw::{PIXELS_BLOB, UiTexture};
use crate::text::UiFont;

/// The imported assets by GUID, and those imported since the labels last followed them.
#[derive(Default)]
pub(super) struct Assets {
    changes: Option<ChangeCursor>,
    by_guid: HashMap<[u32; 4], Entity>,
    pending: Vec<Entity>,
}

impl Assets {
    /// Indexes the assets imported since the last call (all of them the first time).
    pub(super) fn refresh(&mut self, world: &mut World) {
        let Some(id) = world.component_id::<Asset>() else {
            return;
        };
        let read = match &mut self.changes {
            Some(c) => world.read_changes(c).map(<[Entity]>::to_vec),
            None => {
                self.changes = Some(world.track_changes(id));
                None
            }
        };
        let changed = read.unwrap_or_else(|| {
            crate::all::<Asset>(world)
                .into_iter()
                .map(|(e, _)| e)
                .collect()
        });
        for &e in &changed {
            if let Some(g) = world.get::<Guid>(e) {
                self.by_guid.insert(g.value, e);
            }
        }
        self.pending.extend(changed);
    }

    /// The assets imported since the last call, with their re-imported textures copied again.
    pub(super) fn take_changed(&mut self, world: &mut World) -> Vec<Changed> {
        let mut out = vec![];
        for e in std::mem::take(&mut self.pending) {
            if world.get::<UiTexture>(e).is_some() {
                mirror(world, e);
            }
            out.push(Changed {
                guid: world.get::<Guid>(e).map(|g| g.value),
                image: e.to_bits(),
                size: world
                    .get::<UiTexture>(e)
                    .map(|t| [t.width as f32, t.height as f32]),
            });
        }
        out
    }
}

/// An asset imported (again): its GUID and, as an image, its texture's size.
pub(super) struct Changed {
    guid: Option<[u32; 4]>,
    image: u64,
    size: Option<[f32; 2]>,
}

/// Path lookups of one parse: the assets they found, and the GUIDs of paths that named no
/// imported asset (an error in the log, no item, as Godot's failed loads).
pub(super) struct Lookup<'a> {
    world: &'a World,
    assets: &'a Assets,
    pub missed: RefCell<Vec<[u32; 4]>>,
    pub found: RefCell<Vec<Entity>>,
}

impl<'a> Lookup<'a> {
    pub(super) fn new(world: &'a World, assets: &'a Assets) -> Self {
        Lookup {
            world,
            assets,
            missed: RefCell::default(),
            found: RefCell::default(),
        }
    }

    pub(super) fn world(&self) -> &'a World {
        self.world
    }

    fn asset<T: luna_ecs::Component>(&self, path: &str, what: &str) -> Option<(Entity, &'a T)> {
        let guid = asset_guid(path);
        let found = (guid
            .and_then(|g| self.assets.by_guid.get(&g.value))
            .copied())
        .filter(|&e| (self.world.get::<Asset>(e)).is_some_and(|a| a.state == Asset::READY))
        .and_then(|e| Some((e, self.world.get::<T>(e)?)));
        match (found, guid) {
            (Some(f), _) => return Some(f),
            (None, Some(g)) => self.missed.borrow_mut().push(g.value),
            (None, None) => {}
        }
        log::error!("rich text: `{path}` names no imported {what}");
        None
    }

    /// The image of `path`: its texture and size.
    pub(super) fn image(&self, path: &str) -> Option<(u64, [f32; 2])> {
        let (e, t) = self.asset::<Texture>(path, "image")?;
        self.found.borrow_mut().push(e);
        Some((e.to_bits(), [t.width as f32, t.height as f32]))
    }

    /// The font of `path`.
    pub(super) fn font(&self, path: &str) -> Option<u64> {
        self.asset::<UiFont>(path, "font").map(|(e, _)| e.to_bits())
    }
}

/// Copies asset `e`'s renderer texture into its `UiTexture`, once found and when imported again.
// shortcut: the pixels are held twice (renderer and UI); share them when UI textures may be
// renderer textures.
pub(super) fn mirror(world: &mut World, e: Entity) {
    let Some(&Texture { width, height }) = world.get::<Texture>(e) else {
        return;
    };
    let from = world.blob_id(luna_renderer::PIXELS_BLOB);
    let pixels = from.and_then(|b| world.blob(e, b)).map(<[u8]>::to_vec);
    let to = world.register_blob(PIXELS_BLOB);
    world.insert(e, (UiTexture { width, height },));
    world.set_blob(e, to, pixels.unwrap_or_default());
}

/// Follows the assets imported since the last frame in `doc`: its images take their
/// texture's new size (Godot's `_texture_changed`). Returns whether a size changed, and
/// whether a path of its last parse named one of them while it was missing.
pub(super) fn follow(doc: &mut RichDoc, missed: &[[u32; 4]], changed: &[Changed]) -> (bool, bool) {
    let mut resized = false;
    let mut found = false;
    for c in changed {
        if let Some(size) = c.size {
            resized |= doc.texture_changed(c.image, size);
        }
        found |= c.guid.is_some_and(|g| missed.contains(&g));
    }
    (resized, found)
}
