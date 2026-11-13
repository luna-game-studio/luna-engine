//! The `.gltf` and `.glb` importer. The asset gets the parts `textures/<name>` (images embedded
//! in the file), `materials/<name>`, `meshes/<name>` (each glTF mesh built into virtual
//! geometry, its primitives' materials as cluster slots) and `scene`, the node tree tagged
//! `Prefab`. The scan names the external buffers as files and the external images as assets,
//! which materials then reference instead of embedding a copy.

use std::collections::HashMap;

use glam::{Quat, Vec3};
use gltf::Gltf;
use luna_abi::status;
use luna_app::ApiCall;
use luna_ecs::{Entity, Prefab, Registry};
use luna_scene::{DEPS_BLOB, Import, Name, SOURCE_BLOB, Transform};
use luna_vgeo::builder::SourceMesh;

use super::{GltfImport, decode_image, fit, set_texture, settings};
use crate::{
    Camera, DirectionalLight, MAX_MATERIAL_SLOTS, MESH_BLOB, Material, MaterialSlots, Mesh,
    MeshInstance, PointLight, SpotLight,
};

/// `luna.render_import.gltf`: entry 0 imports, entry 1 scans.
pub(super) fn import_gltf(call: &mut ApiCall) -> i32 {
    let Ok(input) = call.input::<Import>() else {
        return status::INVALID;
    };
    let Some(source) = input.source else {
        return status::INVALID;
    };
    let entry = call.entry;
    let Some(w) = call.registry.write() else {
        return status::WRONG_PHASE;
    };
    let blob = w.register_blob(SOURCE_BLOB);
    let Some(bytes) = w.blob(source, blob).map(<[u8]>::to_vec) else {
        return status::NOT_FOUND;
    };
    let Ok(gltf) = Gltf::from_slice(&bytes) else {
        return status::INVALID;
    };
    let deps = dependencies(&gltf);
    if entry == 1 {
        let lines: Vec<String> = deps.iter().map(|(k, uri)| format!("{k} {uri}")).collect();
        let blob = w.register_blob(DEPS_BLOB);
        w.set_blob(source, blob, lines.join("\n").into_bytes());
        return status::OK;
    }
    let Some(asset) = input.asset else {
        return status::INVALID;
    };
    // The pipeline hands the dependencies in as children of the source, in the scan's order.
    let given: HashMap<String, Entity> = deps
        .into_iter()
        .map(|d| d.1)
        .zip(w.children(source).collect::<Vec<_>>())
        .collect();
    let s = settings::<GltfImport>(w, input.settings);
    match build(w, asset, &gltf, &given, s) {
        Ok(()) => status::OK,
        Err(s) => s,
    }
}

/// What the document names outside itself, each once: buffers as `file` and images as `asset`
/// lines' kind and path (URIs percent-decoded; data URIs are inside).
fn dependencies(gltf: &Gltf) -> Vec<(&'static str, String)> {
    let buffers = gltf.buffers().filter_map(|b| match b.source() {
        gltf::buffer::Source::Uri(uri) => Some(("file", uri)),
        gltf::buffer::Source::Bin => None,
    });
    let images = gltf.images().filter_map(|i| match i.source() {
        gltf::image::Source::Uri { uri, .. } => Some(("asset", uri)),
        gltf::image::Source::View { .. } => None,
    });
    let mut out: Vec<(&str, String)> = vec![];
    for (kind, uri) in buffers.chain(images) {
        let path = unescape(uri);
        if !uri.starts_with("data:") && !out.iter().any(|d| d.1 == path) {
            out.push((kind, path));
        }
    }
    out
}

/// `%xx` escapes of a URI decoded.
fn unescape(uri: &str) -> String {
    let b = uri.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = b
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok());
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(byte) if b[i] == b'%' => {
                out.push(byte);
                i += 3;
            }
            _ => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The bytes of a `data:…;base64,…` URI.
fn data_uri(uri: &str) -> Option<Vec<u8>> {
    let (head, data) = uri.strip_prefix("data:")?.split_once(',')?;
    if !head.ends_with(";base64") {
        return Some(unescape(data).into_bytes());
    }
    let value = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let mut out = Vec::with_capacity(data.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for c in data.bytes().filter(|&c| c != b'=') {
        acc = acc << 6 | u32::from(value(c)?);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// Makes `name` a word (letters, digits, `_`, `-` and `.`, not starting with a digit, `-` or
/// `.`), else `fallback`, then unique among `taken` with a `_<n>` suffix; adds it to `taken`.
fn unique(name: Option<&str>, fallback: String, taken: &mut Vec<String>) -> String {
    let word: String = name
        .unwrap_or_default()
        .chars()
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '_' | '-' | '.' => c,
            _ => '_',
        })
        .collect();
    let mut base = match word.chars().next() {
        None => fallback,
        Some(c) if c.is_ascii_alphabetic() || c == '_' => word,
        Some(_) => format!("_{word}"),
    };
    if ["true", "false", "none", "inf", "nan"].contains(&base.as_str()) {
        base.push('_');
    }
    let mut name = base.clone();
    let mut n = 0;
    while taken.contains(&name) {
        n += 1;
        name = format!("{base}_{n}");
    }
    taken.push(name.clone());
    name
}

/// An entity named `name`, the last child of `parent`.
fn child(w: &mut Registry, parent: Entity, name: &str) -> Entity {
    let name = w.intern(name).0;
    let e = w.spawn((Name { name },));
    w.attach(e, parent, None).unwrap();
    e
}

/// The group entity `name` below the asset, spawned on first use.
fn group(w: &mut Registry, asset: Entity, name: &str, at: &mut Option<Entity>) -> Entity {
    *at.get_or_insert_with(|| child(w, asset, name))
}

/// Writes the parts of `gltf` below `asset`. `given` holds the dependencies by path.
fn build(
    w: &mut Registry,
    asset: Entity,
    gltf: &Gltf,
    given: &HashMap<String, Entity>,
    s: GltfImport,
) -> Result<(), i32> {
    let source = w.register_blob(SOURCE_BLOB);
    let mut buffers = vec![];
    for b in gltf.buffers() {
        let bytes = match b.source() {
            gltf::buffer::Source::Bin => gltf.blob.clone(),
            gltf::buffer::Source::Uri(uri) if uri.starts_with("data:") => data_uri(uri),
            gltf::buffer::Source::Uri(uri) => given
                .get(&unescape(uri))
                .and_then(|&e| w.blob(e, source))
                .map(<[u8]>::to_vec),
        };
        match bytes {
            Some(bytes) if bytes.len() >= b.length() => buffers.push(bytes),
            _ => return Err(status::INVALID),
        }
    }

    // Images: embedded ones become texture parts, external ones are the assets handed in.
    let (mut textures, mut taken) = (None, vec![]);
    let mut images = vec![];
    for image in gltf.images() {
        let bytes = match image.source() {
            gltf::image::Source::View { view, .. } => {
                let buffer = &buffers[view.buffer().index()];
                let range = view.offset()..view.offset() + view.length();
                buffer.get(range).ok_or(status::INVALID)?.to_vec()
            }
            gltf::image::Source::Uri { uri, .. } if uri.starts_with("data:") => {
                data_uri(uri).ok_or(status::INVALID)?
            }
            gltf::image::Source::Uri { uri, .. } => {
                images.push(given.get(&unescape(uri)).copied());
                continue;
            }
        };
        let (width, height, rgba) = decode_image(&bytes).ok_or(status::INVALID)?;
        let (width, height, rgba) = fit(width, height, rgba, s.max_texture_size);
        let name = unique(
            image.name(),
            format!("texture_{}", image.index()),
            &mut taken,
        );
        let g = group(w, asset, "textures", &mut textures);
        let e = child(w, g, &name);
        set_texture(w, e, width, height, rgba);
        images.push(Some(e));
    }
    let image_of = |t: gltf::texture::Texture| images[t.source().index()];

    let (mut group_at, mut taken) = (None, vec![]);
    let mut materials = vec![];
    for m in gltf.materials() {
        let Some(index) = m.index() else { continue };
        let pbr = m.pbr_metallic_roughness();
        let [r, g, b, a] = pbr.base_color_factor();
        // The mode says what alpha means. OPAQUE: nothing, so the surface is whole -- alpha 1, and
        // a cutoff too small to drop a fragment, which keeps an image that happens to carry alpha
        // from blending it. MASK: a cutout at its cutoff. BLEND: blended, which is alpha without a
        // cutoff.
        let (alpha, alpha_cutoff) = match m.alpha_mode() {
            gltf::material::AlphaMode::Opaque => (1.0, 0.001),
            gltf::material::AlphaMode::Mask => (a, m.alpha_cutoff().unwrap_or(0.5)),
            gltf::material::AlphaMode::Blend => (a, 0.0),
        };
        let material = Material {
            base_color: [r, g, b, alpha],
            metallic: pbr.metallic_factor(),
            roughness: pbr.roughness_factor(),
            emissive: m.emissive_factor(),
            emissive_tex: m.emissive_texture().and_then(|t| image_of(t.texture())),
            base_color_tex: pbr.base_color_texture().and_then(|t| image_of(t.texture())),
            normal_tex: m.normal_texture().and_then(|t| image_of(t.texture())),
            metal_rough_tex: (pbr.metallic_roughness_texture()).and_then(|t| image_of(t.texture())),
            translucency: 1,
            distortion: 0.0,
            // glTF has no lightmap channel; its occlusion texture is not one.
            lightmap_tex: None,
            alpha_cutoff,
        };
        let name = unique(m.name(), format!("material_{index}"), &mut taken);
        let g = group(w, asset, "materials", &mut group_at);
        let e = child(w, g, &name);
        w.insert(e, (material,));
        materials.push(e);
    }

    let (mut group_at, mut taken) = (None, vec![]);
    let mut meshes = vec![];
    for m in gltf.meshes() {
        let Some((source, used)) = source_mesh(&m, &buffers, s.scale)? else {
            meshes.push(None);
            continue;
        };
        let name = unique(m.name(), format!("mesh_{}", m.index()), &mut taken);
        let g = group(w, asset, "meshes", &mut group_at);
        let e = child(w, g, &name);
        w.insert(e, (Mesh {},));
        let blob = w.register_blob(MESH_BLOB);
        w.set_blob(e, blob, luna_vgeo::builder::build(&source).to_bytes());
        let of = |i: Option<usize>| i.map(|i| materials[i]);
        let material = match used[..] {
            [one] => of(one),
            _ => {
                let mut list = MaterialSlots::default();
                for (slot, &m) in list.materials.iter_mut().zip(&used) {
                    *slot = of(m);
                }
                w.insert(e, (list,));
                Some(e)
            }
        };
        meshes.push(Some(MeshInstance {
            mesh: Some(e),
            material,
        }));
    }

    let Some(scene) = gltf.default_scene().or_else(|| gltf.scenes().next()) else {
        return Ok(());
    };
    let root = child(w, asset, "scene");
    w.insert(root, (Transform::IDENTITY, Prefab {}));
    let nodes = Nodes { meshes, s };
    let mut taken = vec![];
    for node in scene.nodes() {
        nodes.spawn(w, root, &node, Quat::IDENTITY, &mut taken);
    }
    Ok(())
}

/// The triangles of `mesh`'s primitives as one source mesh with `scale` applied, each
/// primitive's material in a slot, and the material index (none for the default) of each slot;
/// none for a mesh without triangles.
#[allow(clippy::type_complexity)]
fn source_mesh(
    mesh: &gltf::Mesh,
    buffers: &[Vec<u8>],
    scale: f32,
) -> Result<Option<(SourceMesh, Vec<Option<usize>>)>, i32> {
    let mut out = SourceMesh::default();
    let mut used: Vec<Option<usize>> = vec![];
    for p in mesh.primitives() {
        if p.mode() != gltf::mesh::Mode::Triangles {
            continue;
        }
        let r = p.reader(|b| buffers.get(b.index()).map(Vec::as_slice));
        let Some(positions) = r.read_positions() else {
            continue;
        };
        let base = out.positions.len() as u32;
        out.positions
            .extend(positions.map(|p| p.map(|x| x * scale)));
        let count = out.positions.len() as u32 - base;
        let indices: Vec<u32> = match r.read_indices() {
            Some(i) => i.into_u32().collect(),
            None => (0..count).collect(),
        };
        if !indices.len().is_multiple_of(3) || indices.iter().any(|&i| i >= count) {
            return Err(status::INVALID);
        }
        let mut normals: Vec<[f32; 3]> = r.read_normals().map_or(vec![], Iterator::collect);
        if normals.len() != count as usize {
            normals = smooth_normals(&out.positions[base as usize..], &indices);
        }
        out.normals.extend(normals);
        let uvs = r
            .read_tex_coords(0)
            .map(|t| t.into_f32().collect::<Vec<_>>());
        out.uvs.extend(
            uvs.filter(|u| u.len() == count as usize)
                .unwrap_or(vec![[0.0; 2]; count as usize]),
        );
        let material = p.material().index();
        let slot = used.iter().position(|&m| m == material).unwrap_or_else(|| {
            used.push(material);
            used.len() - 1
        });
        // shortcut: materials past the 16th of one mesh draw with the 16th; split such a mesh
        // into several once a model needs more.
        let slot = slot.min(MAX_MATERIAL_SLOTS - 1) as u8;
        out.materials
            .extend(std::iter::repeat_n(slot, indices.len() / 3));
        out.indices.extend(indices.iter().map(|i| i + base));
    }
    if out.indices.is_empty() {
        return Ok(None);
    }
    used.truncate(MAX_MATERIAL_SLOTS);
    Ok(Some((out, used)))
}

/// Per-vertex normals: the sum of the normals of the triangles around each vertex, weighted by
/// their area.
fn smooth_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut sum = vec![Vec3::ZERO; positions.len()];
    for t in indices.as_chunks::<3>().0 {
        let [a, b, c] = t.map(|i| Vec3::from_array(positions[i as usize]));
        let n = (b - a).cross(c - a);
        for &i in t {
            sum[i as usize] += n;
        }
    }
    sum.iter()
        .map(|n| n.try_normalize().unwrap_or(Vec3::Z).to_array())
        .collect()
}

/// What node entities are made of.
struct Nodes {
    meshes: Vec<Option<MeshInstance>>,
    s: GltfImport,
}

impl Nodes {
    /// Spawns `node` and its subtree below `parent`, whose rotation in the scene is `turn`.
    fn spawn(
        &self,
        w: &mut Registry,
        parent: Entity,
        node: &gltf::Node,
        turn: Quat,
        taken: &mut Vec<String>,
    ) {
        let (translation, rotation, scale) = node.transform().decomposed();
        let pose = Transform {
            translation: translation.map(|x| x * self.s.scale),
            rotation,
            scale,
        };
        let name = unique(node.name(), format!("node_{}", node.index()), taken);
        let e = child(w, parent, &name);
        w.insert(e, (pose, Prefab {}));
        if let Some(m) = node.mesh().and_then(|m| self.meshes[m.index()]) {
            w.insert(e, (m,));
        }
        let camera = node.camera().filter(|_| self.s.cameras);
        if let Some(gltf::camera::Projection::Perspective(p)) =
            camera.as_ref().map(|c| c.projection())
        {
            // Placed with the model, not looking through it until a game turns it on.
            let camera = Camera {
                fov_y: p.yfov(),
                near: p.znear(),
                active: 0,
                target: None,
            };
            w.insert(e, (camera,));
        }
        let turn = turn * Quat::from_array(rotation);
        if let Some(light) = node.light().filter(|_| self.s.lights) {
            let (color, intensity) = (light.color(), light.intensity());
            match light.kind() {
                gltf::khr_lights_punctual::Kind::Directional => {
                    let direction = (turn * Vec3::NEG_Z).to_array();
                    let sun = DirectionalLight {
                        direction,
                        color,
                        illuminance: intensity,
                    };
                    w.insert(e, (sun,));
                }
                // A spot keeps its cone; the point light is the case with none.
                gltf::khr_lights_punctual::Kind::Spot {
                    inner_cone_angle,
                    outer_cone_angle,
                } => {
                    let range = light.range().unwrap_or((intensity * 100.0).sqrt());
                    // The cone softens over the last quarter of its outer angle here rather than
                    // over the inner one glTF names, so `inner_cone_angle` has no field to go in.
                    let _ = inner_cone_angle;
                    let cone = SpotLight {
                        color,
                        intensity,
                        range: range * self.s.scale,
                        // Down the node's own -Z: the entity carries the node's rotation, and a
                        // spot's direction is read in its entity's axes.
                        direction: Vec3::NEG_Z.to_array(),
                        outer_angle: outer_cone_angle,
                    };
                    w.insert(e, (cone,));
                }
                gltf::khr_lights_punctual::Kind::Point => {
                    // Without a range, where the light falls below 0.01 per square metre.
                    let range = light.range().unwrap_or((intensity * 100.0).sqrt());
                    let lamp = PointLight {
                        color,
                        intensity,
                        range: range * self.s.scale,
                    };
                    w.insert(e, (lamp,));
                }
            }
        }
        let mut taken = vec![];
        for c in node.children() {
            self.spawn(w, e, &c, turn, &mut taken);
        }
    }
}
