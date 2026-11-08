//! Golden glyph images: PNG files under `tests/golden/images`, compared with a tolerance of
//! 2 levels on at most 0.5 % of the samples. `LUNA_UPDATE_GOLDENS=1 cargo test` rewrites them.

use luna_text::GlyphImage;

/// Compares `image` with the golden PNG `name` (read from disk natively, compiled in on wasm32).
#[macro_export]
macro_rules! assert_golden {
    ($name:literal, $image:expr) => {{
        #[cfg(target_arch = "wasm32")]
        let bytes: Option<Vec<u8>> = Some(
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/golden/images/",
                $name,
                ".png"
            ))
            .to_vec(),
        );
        #[cfg(not(target_arch = "wasm32"))]
        let bytes = $crate::golden::read_or_update($name, &$image);
        $crate::golden::compare($name, bytes, &$image);
    }};
}

#[cfg(not(target_arch = "wasm32"))]
fn channels(format: luna_text::ImageFormat) -> usize {
    match format {
        luna_text::ImageFormat::Coverage => 1,
        _ => 4,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn encode(image: &GlyphImage) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, image.width, image.height);
    enc.set_color(match channels(image.format) {
        1 => png::ColorType::Grayscale,
        _ => png::ColorType::Rgba,
    });
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().unwrap();
    writer.write_image_data(&image.data).unwrap();
    writer.finish().unwrap();
    out
}

fn decode(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn read_or_update(name: &str, image: &GlyphImage) -> Option<Vec<u8>> {
    let path = format!(
        "{}/tests/golden/images/{name}.png",
        env!("CARGO_MANIFEST_DIR")
    );
    if std::env::var_os("LUNA_UPDATE_GOLDENS").is_some() {
        std::fs::write(&path, encode(image)).unwrap();
    }
    std::fs::read(&path).ok()
}

pub fn compare(name: &str, golden: Option<Vec<u8>>, image: &GlyphImage) {
    let golden =
        golden.unwrap_or_else(|| panic!("golden {name} missing; run with LUNA_UPDATE_GOLDENS=1"));
    let (w, h, data) = decode(&golden);
    assert_eq!(
        (w, h),
        (image.width, image.height),
        "golden {name}: size differs"
    );
    assert_eq!(
        data.len(),
        image.data.len(),
        "golden {name}: format differs"
    );
    let off = data
        .iter()
        .zip(&image.data)
        .filter(|(a, b)| a.abs_diff(**b) > 2)
        .count();
    assert!(
        off * 200 <= data.len(),
        "golden {name}: {off} of {} samples differ by more than 2",
        data.len()
    );
}
