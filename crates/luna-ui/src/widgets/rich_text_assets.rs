//! Images and fonts rich text names by asset path: the `luna.assets` entity of that path
//! (`luna_scene::find_path`), once imported, resident or a stub. An image is the asset's
//! `luna-renderer::Texture`, given a `UiTexture` of its size on the same entity, which UI
//! drawing reads and samples from the `Texture`'s own texels; a font is the asset's `UiFont`.
//! The label records the assets it found in `luna-ui::rich_assets`, so they stay loaded while
//! it shows them and a stub among them loads again. Labels follow their assets: images whose
//! texture is imported again take its new size, and a label whose text named a missing asset
//! parses it again once that is imported.

use std::cell::RefCell;

use luna_ecs::{ChangeFeed, ChangeLogKey, Entity, Poll, Registry};
use luna_renderer::Texture;
use luna_scene::{Asset, AssetId};
use luna_text::rich::RichDoc;

use super::RICH_ASSETS_BLOB;
use crate::draw::UiTexture;
use crate::text::UiFont;

/// The assets imported since the labels last followed them.
#[derive(Default)]
pub(super) struct Assets {
    feed: ChangeFeed,
    pending: Vec<Entity>,
}

impl Assets {
    /// Notes the assets imported since the last call (all of them the first time).
    pub(super) fn refresh(&mut self, registry: &mut Registry) {
        if registry.component_id::<Asset>().is_none() {
            return;
        }
        let changed = match self.feed.poll(registry, |w| {
            vec![ChangeLogKey::Component(w.register::<Asset>())]
        }) {
            Poll::Changed(changed) => changed,
            Poll::Nothing => return,
            Poll::Missed => crate::all::<Asset>(registry)
                .into_iter()
                .map(|(e, _)| e)
                .collect(),
        };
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

    /// The asset of `path` with its `T`, resident or a stub (which the label then holds, so it
    /// loads again).
    fn asset<T: luna_ecs::Component>(&self, path: &str, what: &str) -> Option<(Entity, &'a T)> {
        let usable = |a: &Asset| matches!(a.state, Asset::READY | Asset::UNLOADED);
        let found = luna_scene::find_path(self.registry, path)
            .filter(|&e| (self.registry.get::<Asset>(e)).is_some_and(usable))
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
        let (e, _) = self.asset::<UiFont>(path, "font")?;
        self.found.borrow_mut().push(e);
        Some(e.to_bits())
    }
}

/// Records on label `e` the assets its paths `found` (added to those it held when `keep`), so
/// they stay loaded while it shows them, and gives the images among them their `UiTexture`.
pub(super) fn hold(registry: &mut Registry, e: Entity, found: &[Entity], keep: bool) {
    for &t in found {
        mirror(registry, t);
    }
    let id = registry.register_blob(RICH_ASSETS_BLOB);
    let held = registry.blob(e, id).unwrap_or_default();
    let mut all: Vec<u64> = (held.as_chunks::<8>().0.iter())
        .map(|b| u64::from_le_bytes(*b))
        .filter(|_| keep)
        .chain(found.iter().map(|t| t.to_bits()))
        .collect();
    all.sort_unstable();
    all.dedup();
    let bytes: Vec<u8> = all.iter().flat_map(|b| b.to_le_bytes()).collect();
    if held != bytes {
        match bytes.is_empty() {
            true => registry.remove_blob(e, id),
            false => registry.set_blob(e, id, bytes),
        };
    }
}

/// Gives asset `e`'s renderer texture a `UiTexture` of its size, once found and when imported
/// again. With no pixels of its own the UI draws the `Texture`'s texels, and while the asset is
/// a stub, which has none, its transparent placeholder.
pub(super) fn mirror(registry: &mut Registry, e: Entity) {
    let Some(&Texture { width, height }) = registry.get::<Texture>(e) else {
        return;
    };
    let t = UiTexture { width, height };
    if registry.get::<UiTexture>(e) != Some(&t) {
        registry.insert(e, (t,));
    }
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
