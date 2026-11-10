//! Images and fonts rich text names by asset path: the `luna.assets` entity of that path
//! (`luna_scene::find_path`), once imported. An image is the asset's `luna-renderer::Texture`,
//! copied into a `UiTexture` on the same entity (UI drawing reads only those); a font is the
//! asset's `UiFont`. Labels follow their assets: images whose texture is imported again take
//! its new size, and a label whose text named a missing asset parses it again once that is
//! imported.

use std::cell::RefCell;

use luna_ecs::{ChangeCursor, Entity, Registry};
use luna_renderer::Texture;
use luna_scene::{Asset, AssetId};
use luna_text::rich::RichDoc;

use crate::draw::{PIXELS_BLOB, UiTexture};
use crate::text::UiFont;

/// The assets imported since the labels last followed them.
#[derive(Default)]
pub(super) struct Assets {
    changes: Option<ChangeCursor>,
    pending: Vec<Entity>,
}

impl Assets {
    /// Notes the assets imported since the last call (all of them the first time).
    pub(super) fn refresh(&mut self, registry: &mut Registry) {
        let Some(id) = registry.component_id::<Asset>() else {
            return;
        };
        let read = match &mut self.changes {
            Some(c) => registry.read_changes(c).map(<[Entity]>::to_vec),
            None => {
                self.changes = Some(registry.track_changes(id));
                None
            }
        };
        let changed = read.unwrap_or_else(|| {
            crate::all::<Asset>(registry)
                .into_iter()
                .map(|(e, _)| e)
                .collect()
        });
        self.pending.extend(changed);
    }

    /// The assets imported since the last call, with their re-imported textures copied again.
    pub(super) fn take_changed(&mut self, registry: &mut Registry) -> Vec<Changed> {
        let mut out = vec![];
        for e in std::mem::take(&mut self.pending) {
            if registry.get::<UiTexture>(e).is_some() {
                mirror(registry, e);
            }
            out.push(Changed {
                path: (registry.get::<AssetId>(e))
                    .and_then(|a| luna_scene::asset_path(registry, a.id)),
                image: e.to_bits(),
                size: registry
                    .get::<UiTexture>(e)
                    .map(|t| [t.width as f32, t.height as f32]),
            });
        }
        out
    }
}

/// An asset imported (again): its path and, as an image, its texture's size.
pub(super) struct Changed {
    path: Option<String>,
    image: u64,
    size: Option<[f32; 2]>,
}

/// Path lookups of one parse: the assets they found, and the paths that named no imported
/// asset (an error in the log, no item, as Godot's failed loads).
pub(super) struct Lookup<'a> {
    registry: &'a Registry,
    pub missed: RefCell<Vec<String>>,
    pub found: RefCell<Vec<Entity>>,
}

impl<'a> Lookup<'a> {
    pub(super) fn new(registry: &'a Registry) -> Self {
        Lookup {
            registry,
            missed: RefCell::default(),
            found: RefCell::default(),
        }
    }

    pub(super) fn registry(&self) -> &'a Registry {
        self.registry
    }

    fn asset<T: luna_ecs::Component>(&self, path: &str, what: &str) -> Option<(Entity, &'a T)> {
        let found = luna_scene::find_path(self.registry, path)
            .filter(|&e| (self.registry.get::<Asset>(e)).is_some_and(|a| a.state == Asset::READY))
            .and_then(|e| Some((e, self.registry.get::<T>(e)?)));
        if found.is_some() {
            return found;
        }
        self.missed.borrow_mut().push(normal(path));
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
pub(super) fn mirror(registry: &mut Registry, e: Entity) {
    let Some(&Texture { width, height }) = registry.get::<Texture>(e) else {
        return;
    };
    let from = registry.blob_id(luna_renderer::PIXELS_BLOB);
    let pixels = from.and_then(|b| registry.blob(e, b)).map(<[u8]>::to_vec);
    let to = registry.register_blob(PIXELS_BLOB);
    registry.insert(e, (UiTexture { width, height },));
    registry.set_blob(e, to, pixels.unwrap_or_default());
}

/// Follows the assets imported since the last frame in `doc`: its images take their
/// texture's new size (Godot's `_texture_changed`). Returns whether a size changed, and
/// whether a path of its last parse named one of them while it was missing.
pub(super) fn follow(doc: &mut RichDoc, missed: &[String], changed: &[Changed]) -> (bool, bool) {
    let mut resized = false;
    let mut found = false;
    for c in changed {
        if let Some(size) = c.size {
            resized |= doc.texture_changed(c.image, size);
        }
        found |= c.path.as_ref().is_some_and(|p| missed.contains(p));
    }
    (resized, found)
}

/// `path` as the project names it (`./a.png` is `a.png`).
fn normal(path: &str) -> String {
    luna_platform::Assets::new("")
        .resolve(path)
        .unwrap_or_else(|_| path.to_string())
}
