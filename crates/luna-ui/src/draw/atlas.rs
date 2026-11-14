//! Texture entities on the GPU: images up to `ATLAS_MAX` texels a side share atlas pages, larger
//! ones get a texture of their own.

use std::collections::HashMap;

use super::{Images, UiImage};
use luna_ecs::Entity;

use super::paint::TexRef;

/// Edge of an atlas page.
pub(crate) const PAGE: u32 = 1024;
/// Images up to this many texels a side go into the atlas.
pub(crate) const ATLAS_MAX: u32 = 256;

struct Shelf {
    y: u32,
    height: u32,
    x: u32,
}

struct Page {
    id: u32,
    shelves: Vec<Shelf>,
}

#[derive(Default)]
pub(crate) struct Textures {
    placed: HashMap<Entity, TexRef>,
    pages: Vec<Page>,
    next_id: u32,
}

impl Textures {
    pub fn get(&self, e: Entity) -> Option<TexRef> {
        self.placed.get(&e).copied()
    }

    /// Atlas pages and loose textures in use.
    pub fn counts(&self) -> (usize, usize) {
        let loose = self
            .placed
            .values()
            .filter(|t| !self.pages.iter().any(|p| p.id == t.id))
            .count();
        (self.pages.len(), loose)
    }

    /// Puts `image` (straight RGBA8, `width * height * 4` bytes) where it is drawn from; `None`
    /// forgets `e`. Returns where it is now when that differs from before.
    pub fn place(
        &mut self,
        e: Entity,
        image: Option<UiImage>,
        ui: &mut Images,
    ) -> Option<Option<TexRef>> {
        let old = self.placed.get(&e).copied();
        let Some(image) = image else {
            self.placed.remove(&e);
            if let Some(t) = old
                && !self.pages.iter().any(|p| p.id == t.id)
            {
                ui.textures.remove(&t.id);
            }
            return old.is_some().then_some(None);
        };
        let (w, h) = (image.width, image.height);
        let same_size = old.is_some_and(|t| t.atlas[2..] == [w as f32, h as f32]);
        let t = match old {
            Some(t) if same_size => t,
            _ if w <= ATLAS_MAX && h <= ATLAS_MAX => {
                if let Some(t) = old.filter(|t| !self.pages.iter().any(|p| p.id == t.id)) {
                    ui.textures.remove(&t.id);
                }
                // shortcut: a moved or dropped atlas image leaves its old spot unused; repack
                // or evict once long-running apps churn through images.
                self.allocate(w, h, ui)
            }
            _ => {
                let id = match old.filter(|t| !self.pages.iter().any(|p| p.id == t.id)) {
                    Some(t) => t.id,
                    None => self.id(),
                };
                TexRef {
                    id,
                    atlas: [0.0, 0.0, w as f32, h as f32],
                }
            }
        };
        let [x, y] = [t.atlas[0] as u32, t.atlas[1] as u32];
        if self.pages.iter().any(|p| p.id == t.id) {
            let page = ui.textures.get_mut(&t.id).unwrap();
            for row in 0..h {
                let src = &image.rgba[(row * w * 4) as usize..][..(w * 4) as usize];
                let at = (((y + row) * PAGE + x) * 4) as usize;
                page.rgba[at..at + src.len()].copy_from_slice(src);
            }
        } else {
            ui.textures.insert(t.id, image);
        }
        ui.written.push((t.id, [x, y, w, h]));
        self.placed.insert(e, t);
        (old != Some(t)).then_some(Some(t))
    }

    /// Draws render target `e` (`size` texels, `None` forgets it) as a texture of its own.
    /// Returns where it is now when that differs from before.
    pub fn place_target(
        &mut self,
        e: Entity,
        size: Option<[u32; 2]>,
        ui: &mut Images,
    ) -> Option<Option<TexRef>> {
        // An image of its own the entity drew from before is gone.
        if let Some(t) = self.placed.get(&e)
            && !ui.targets.contains_key(&t.id)
        {
            self.place(e, None, ui);
        }
        let old = self.placed.get(&e).copied();
        let Some([w, h]) = size else {
            if let Some(t) = old {
                self.placed.remove(&e);
                ui.targets.remove(&t.id);
            }
            return old.is_some().then_some(None);
        };
        let id = old.map_or_else(|| self.id(), |t| t.id);
        let t = TexRef {
            id,
            atlas: [0.0, 0.0, w as f32, h as f32],
        };
        ui.targets.insert(id, (e, [w, h]));
        self.placed.insert(e, t);
        (old != Some(t)).then_some(Some(t))
    }

    pub fn id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    /// A free `w` x `h` spot on a shelf of a page, opening shelves and pages as needed.
    fn allocate(&mut self, w: u32, h: u32, ui: &mut Images) -> TexRef {
        let spot = |page: &mut Page| {
            let fits = page
                .shelves
                .iter_mut()
                .filter(|s| s.height >= h && s.x + w <= PAGE)
                .min_by_key(|s| s.height);
            if let Some(s) = fits {
                s.x += w;
                return Some((s.x - w, s.y));
            }
            let y = page.shelves.last().map_or(0, |s| s.y + s.height);
            (y + h <= PAGE).then(|| {
                page.shelves.push(Shelf { y, height: h, x: w });
                (0, y)
            })
        };
        for page in &mut self.pages {
            if let Some((x, y)) = spot(page) {
                return TexRef {
                    id: page.id,
                    atlas: [x as f32, y as f32, w as f32, h as f32],
                };
            }
        }
        let id = self.id();
        ui.textures.insert(
            id,
            UiImage {
                width: PAGE,
                height: PAGE,
                rgba: vec![0; (PAGE * PAGE * 4) as usize],
            },
        );
        let mut page = Page {
            id,
            shelves: vec![],
        };
        let (x, y) = spot(&mut page).unwrap();
        self.pages.push(page);
        TexRef {
            id,
            atlas: [x as f32, y as f32, w as f32, h as f32],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(w: u32, h: u32) -> Option<UiImage> {
        Some(UiImage {
            width: w,
            height: h,
            rgba: vec![7; (w * h * 4) as usize],
        })
    }

    #[test]
    fn small_images_share_a_page_without_overlapping_and_large_ones_are_loose() {
        let mut ui = Images::default();
        let mut t = Textures::default();
        let mut registry = luna_ecs::Registry::new();
        let e: Vec<Entity> = (0..4).map(|_| registry.spawn_empty()).collect();
        let e = |i: usize| e[i];
        let a = t.place(e(1), image(100, 40), &mut ui).unwrap().unwrap();
        let b = t.place(e(2), image(100, 30), &mut ui).unwrap().unwrap();
        let c = t.place(e(3), image(300, 300), &mut ui).unwrap().unwrap();
        assert_eq!(a.id, b.id);
        assert_eq!(
            (a.atlas, b.atlas),
            ([0.0, 0.0, 100.0, 40.0], [100.0, 0.0, 100.0, 30.0])
        );
        assert_ne!(c.id, a.id);
        assert_eq!(ui.textures[&c.id].width, 300);
        assert_eq!(t.counts(), (1, 1));
        // Rewriting with the same size keeps the spot; dropping a loose texture frees it.
        assert_eq!(t.place(e(1), image(100, 40), &mut ui), None);
        assert_eq!(t.place(e(3), None, &mut ui), Some(None));
        assert!(!ui.textures.contains_key(&c.id));
    }
}
