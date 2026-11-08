//! Wavefront OBJ text to a [`SourceMesh`] for the builder.

use crate::builder::SourceMesh;

/// Reads the `v`, `vt`, `vn` and `f` lines of an OBJ file; other lines are ignored. Faces are
/// split into triangle fans; each corner becomes a vertex (the builder welds equal ones). A
/// corner without a normal gets its triangle's, one without a texture coordinate (0, 0); `v` is
/// flipped, since texture rows run top to bottom. Every triangle uses material slot 0.
pub fn parse(text: &str) -> Result<SourceMesh, String> {
    let (mut positions, mut uvs, mut normals) = (Vec::new(), Vec::new(), Vec::new());
    let mut mesh = SourceMesh::default();
    for (n, line) in text.lines().enumerate() {
        let bad = |what: &str| format!("line {}: {what}: `{line}`", n + 1);
        let mut words = line.split_whitespace();
        let numbers = |words: std::str::SplitWhitespace| -> Result<Vec<f32>, String> {
            words
                .map(|w| w.parse::<f32>().map_err(|_| bad("not a number")))
                .collect()
        };
        match words.next() {
            Some("v") => match numbers(words)?[..] {
                [x, y, z, ..] => positions.push([x, y, z]),
                _ => return Err(bad("a position needs x, y and z")),
            },
            Some("vt") => match numbers(words)?[..] {
                [u, v, ..] => uvs.push([u, 1.0 - v]),
                [u] => uvs.push([u, 1.0]),
                _ => return Err(bad("a texture coordinate needs u")),
            },
            Some("vn") => match numbers(words)?[..] {
                [x, y, z] => normals.push([x, y, z]),
                _ => return Err(bad("a normal needs x, y and z")),
            },
            Some("f") => {
                let corners = words
                    .map(|c| corner(c, positions.len(), uvs.len(), normals.len()))
                    .collect::<Option<Vec<_>>>()
                    .ok_or_else(|| bad("a corner names a missing vertex"))?;
                if corners.len() < 3 {
                    return Err(bad("a face needs three corners"));
                }
                for i in 1..corners.len() - 1 {
                    let tri = [corners[0], corners[i], corners[i + 1]];
                    let p = tri.map(|c| positions[c.0]);
                    let face = normalize(cross(sub(p[1], p[0]), sub(p[2], p[0])));
                    for (v, t, vn) in tri {
                        mesh.indices.push(mesh.positions.len() as u32);
                        mesh.positions.push(positions[v]);
                        mesh.uvs.push(t.map_or([0.0; 2], |t| uvs[t]));
                        mesh.normals.push(vn.map_or(face, |vn| normals[vn]));
                    }
                }
            }
            _ => {}
        }
    }
    if mesh.indices.is_empty() {
        return Err("the OBJ file has no faces".into());
    }
    Ok(mesh)
}

/// The position, texture coordinate and normal indices of a corner `v`, `v/vt`, `v//vn` or
/// `v/vt/vn` (1-based, or negative from the end), checked against the counts read so far.
fn corner(
    c: &str,
    vs: usize,
    vts: usize,
    vns: usize,
) -> Option<(usize, Option<usize>, Option<usize>)> {
    let index = |s: &str, count: usize| -> Option<usize> {
        let i: i64 = s.parse().ok()?;
        let i = if i < 0 { count as i64 + i } else { i - 1 };
        (0..count as i64).contains(&i).then_some(i as usize)
    };
    let mut parts = c.split('/');
    let v = index(parts.next()?, vs)?;
    let optional = |s: Option<&str>, count| match s {
        None | Some("") => Some(None),
        Some(s) => index(s, count).map(Some),
    };
    Some((
        v,
        optional(parts.next(), vts)?,
        optional(parts.next(), vns)?,
    ))
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize(a: [f32; 3]) -> [f32; 3] {
    let len = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    if len == 0.0 {
        return [0.0, 0.0, 1.0];
    }
    a.map(|x| x / len)
}
