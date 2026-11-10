//! Material textures: CPU mip chains and resizing, the procedural checker, and uploads.

use luna_rhi::*;

/// A `size` x `size` RGBA8 checkerboard of `cells` x `cells` squares alternating `colors[0]`
/// (top-left) and `colors[1]`.
pub fn checker(size: u32, cells: u32, colors: [[u8; 4]; 2]) -> Vec<u8> {
    let cells = cells.clamp(1, size.max(1));
    (0..size * size)
        .flat_map(|i| {
            let (x, y) = (i % size * cells / size, i / size * cells / size);
            colors[((x + y) % 2) as usize]
        })
        .collect()
}

/// An RGBA8 image and its mips down to 1 x 1, level 0 first. Each texel of a level is the mean of
/// the 2 x 2 texels it covers in the level above (clamped at odd edges).
pub(crate) fn mip_chain(width: u32, height: u32, rgba: &[u8]) -> Vec<(u32, u32, Vec<u8>)> {
    let mut levels = vec![(width, height, rgba.to_vec())];
    while let Some(&(w, h, ref src)) = levels.last()
        && (w > 1 || h > 1)
    {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let texel = |x: u32, y: u32, c: usize| {
            src[((y.min(h - 1) * w + x.min(w - 1)) * 4) as usize + c] as u32
        };
        let next = (0..nw * nh * 4)
            .map(|i| {
                let (p, c) = (i / 4, (i % 4) as usize);
                let (x, y) = (p % nw * 2, p / nw * 2);
                let sum = texel(x, y, c)
                    + texel(x + 1, y, c)
                    + texel(x, y + 1, c)
                    + texel(x + 1, y + 1, c);
                ((sum + 2) / 4) as u8
            })
            .collect();
        levels.push((nw, nh, next));
    }
    levels
}

/// Bilinear resample of an RGBA8 image to `w` x `h`.
// shortcut: images far larger than the target alias; mip them down first if that shows.
pub(crate) fn resize(width: u32, height: u32, rgba: &[u8], w: u32, h: u32) -> Vec<u8> {
    let texel = |x: i64, y: i64, c: usize| {
        let (x, y) = (x.clamp(0, width as i64 - 1), y.clamp(0, height as i64 - 1));
        rgba[((y * width as i64 + x) * 4) as usize + c] as f32
    };
    (0..w * h * 4)
        .map(|i| {
            let (p, c) = (i / 4, (i % 4) as usize);
            let sx = ((p % w) as f32 + 0.5) * width as f32 / w as f32 - 0.5;
            let sy = ((p / w) as f32 + 0.5) * height as f32 / h as f32 - 0.5;
            let (x0, y0) = (sx.floor(), sy.floor());
            let (fx, fy) = (sx - x0, sy - y0);
            let (x0, y0) = (x0 as i64, y0 as i64);
            let top = texel(x0, y0, c) * (1.0 - fx) + texel(x0 + 1, y0, c) * fx;
            let bottom = texel(x0, y0 + 1, c) * (1.0 - fx) + texel(x0 + 1, y0 + 1, c) * fx;
            (top * (1.0 - fy) + bottom * fy).round() as u8
        })
        .collect()
}

/// Writes `levels` into the mips of `layer`.
pub(crate) fn write_levels(
    device: &mut Device,
    texture: TextureHandle,
    layer: u32,
    levels: &[(u32, u32, Vec<u8>)],
) -> Result<()> {
    for (mip, (w, h, data)) in levels.iter().enumerate() {
        let region = TextureRegion {
            texture,
            mip: mip as u32,
            origin: [0, 0, layer],
            size: [*w, *h, 1],
        };
        device.write_texture(region, data, w * 4)?;
    }
    Ok(())
}

/// How many mip levels an image of `width` x `height` has, down to 1 x 1.
pub(crate) fn mip_count(width: u32, height: u32) -> u32 {
    let (mut w, mut h, mut n) = (width.max(1), height.max(1), 1);
    while w > 1 || h > 1 {
        w = (w / 2).max(1);
        h = (h / 2).max(1);
        n += 1;
    }
    n
}

/// The length in bytes of the flattened mip chain of a `width` x `height` RGBA8 image.
pub(crate) fn mip_chain_len(width: u32, height: u32) -> usize {
    let (mut w, mut h) = (width.max(1), height.max(1));
    let mut len = 0;
    loop {
        len += (w * h * 4) as usize;
        if w == 1 && h == 1 {
            break;
        }
        w = (w / 2).max(1);
        h = (h / 2).max(1);
    }
    len
}

/// Uploads a flattened RGBA8 mip chain (level 0 first, each level's texels in order) into `layer`.
pub(crate) fn write_flat_levels(
    device: &mut Device,
    texture: TextureHandle,
    layer: u32,
    width: u32,
    height: u32,
    bytes: &[u8],
) -> Result<()> {
    let (mut w, mut h) = (width.max(1), height.max(1));
    let mut offset = 0;
    let mut mip = 0;
    loop {
        let len = (w * h * 4) as usize;
        let data = bytes.get(offset..offset + len).ok_or_else(|| {
            RhiError::Validation(format!(
                "a {width} x {height} mip chain needs {} bytes, got {}",
                mip_chain_len(width, height),
                bytes.len()
            ))
        })?;
        let region = TextureRegion {
            texture,
            mip,
            origin: [0, 0, layer],
            size: [w, h, 1],
        };
        device.write_texture(region, data, w * 4)?;
        offset += len;
        if w == 1 && h == 1 {
            break;
        }
        w = (w / 2).max(1);
        h = (h / 2).max(1);
        mip += 1;
    }
    Ok(())
}

/// Moves freshly written textures from `CopyDst` to where the material resolve samples them.
pub(crate) fn ready_for_sampling(device: &mut Device, textures: &[TextureHandle]) -> Result<()> {
    let textures = textures
        .iter()
        .map(|&texture| TextureBarrier {
            texture,
            range: TextureRange::ALL,
            before: ResourceState::CopyDst,
            after: ResourceState::ShaderRead(ShaderStages::COMPUTE),
        })
        .collect();
    device.submit(&CommandList {
        commands: vec![Command::Barrier {
            buffers: vec![],
            textures,
        }],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checker_alternates_its_two_colors_by_cell() {
        let (a, b) = ([255, 0, 0, 255], [0, 0, 255, 255]);
        let image = checker(8, 4, [a, b]);
        let at = |x: usize, y: usize| &image[(y * 8 + x) * 4..][..4];
        assert_eq!(
            (at(0, 0), at(1, 1), at(2, 0), at(2, 2)),
            (&a[..], &a[..], &b[..], &a[..])
        );
        assert_eq!(at(7, 0), &b[..]);
    }

    #[test]
    fn mips_average_texel_blocks_down_to_one_texel() {
        let image = [
            0, 0, 0, 255, 100, 100, 100, 255, 20, 20, 20, 255, 40, 40, 40, 255,
        ];
        let levels = mip_chain(2, 2, &image);
        assert_eq!(levels.len(), 2);
        assert_eq!(levels[1], (1, 1, vec![40, 40, 40, 255]));
        let sizes: Vec<_> = mip_chain(5, 2, &[7; 40])
            .iter()
            .map(|l| (l.0, l.1))
            .collect();
        assert_eq!(sizes, [(5, 2), (2, 1), (1, 1)]);
    }

    #[test]
    fn resizing_keeps_flat_regions_and_samples_between_texels() {
        let image = checker(2, 2, [[0, 0, 0, 255], [200, 200, 200, 255]]);
        let big = resize(2, 2, &image, 8, 8);
        assert_eq!(&big[..4], &[0, 0, 0, 255], "the corner keeps its texel");
        assert_eq!(&big[(7 * 8) * 4..][..4], &[200, 200, 200, 255]);
    }
}
