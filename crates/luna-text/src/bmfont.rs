//! BMFont descriptors (AngelCode text and binary version 3).

use std::collections::HashMap;

use crate::fonts::FontError;

/// A bitmap font: glyph images live in page textures named by `pages`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BitmapFont {
    pub face: String,
    pub bold: bool,
    pub italic: bool,
    /// Native pixel size; other sizes scale glyphs by `size / self.size`.
    pub size: u32,
    pub ascent: f32,
    pub descent: f32,
    /// Page texture file names, relative to the descriptor.
    pub pages: Vec<String>,
    /// Glyphs by character code.
    pub glyphs: HashMap<u32, BitmapGlyph>,
    /// Advance adjustment for a (first, second) character pair.
    pub kerning: HashMap<(u32, u32), f32>,
}

#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct BitmapGlyph {
    pub page: u32,
    /// Source rectangle in the page: x, y, width, height.
    pub uv: [f32; 4],
    /// Top-left of the image relative to the pen position on the baseline, y down.
    pub offset: [f32; 2],
    pub advance: f32,
}

pub(crate) fn is_bmfont(bytes: &[u8]) -> bool {
    bytes.starts_with(b"BMF") || bytes.starts_with(b"info ")
}

pub(crate) fn parse(bytes: &[u8]) -> Result<BitmapFont, FontError> {
    let mut font = BitmapFont {
        size: 16,
        ..Default::default()
    };
    let mut line_height = 0.0;
    // shortcut: non-Unicode descriptors are read as Latin-1, the OEM code pages are not mapped; add the tables when such fonts appear.
    if bytes.starts_with(b"BMF") {
        parse_binary(bytes, &mut font, &mut line_height)?;
    } else {
        let text = std::str::from_utf8(bytes).map_err(|e| FontError::Malformed(e.to_string()))?;
        parse_text(text, &mut font, &mut line_height);
    }
    font.descent = line_height - font.ascent;
    // Glyph offsets are read relative to the line top; store them from the baseline.
    for g in font.glyphs.values_mut() {
        g.offset[1] -= font.ascent;
    }
    Ok(font)
}

fn parse_text(text: &str, font: &mut BitmapFont, line_height: &mut f32) {
    for line in text.lines() {
        let (kind, rest) = line.split_once(' ').unwrap_or((line, ""));
        let keys = parse_keys(rest);
        let int = |k: &str| keys.get(k).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
        match kind {
            "info" => {
                font.size = match int("size").unsigned_abs() as u32 {
                    0 => 16,
                    s => s,
                };
                font.bold = int("bold") != 0;
                font.italic = int("italic") != 0;
                font.face = keys.get("face").cloned().unwrap_or_default();
            }
            "common" => {
                *line_height = int("lineHeight") as f32;
                font.ascent = int("base") as f32;
            }
            "page" => {
                let id = int("id") as usize;
                if font.pages.len() <= id {
                    font.pages.resize(id + 1, String::new());
                }
                font.pages[id] = keys.get("file").cloned().unwrap_or_default();
            }
            "char" => {
                let (w, h) = (int("width") as f32, int("height") as f32);
                let advance = int("xadvance") as f32;
                font.glyphs.insert(
                    int("id") as u32,
                    BitmapGlyph {
                        page: int("page") as u32,
                        uv: [int("x") as f32, int("y") as f32, w, h],
                        offset: [int("xoffset") as f32, int("yoffset") as f32],
                        advance: if advance < 0.0 { w + 1.0 } else { advance },
                    },
                );
            }
            "kerning" => {
                font.kerning.insert(
                    (int("first") as u32, int("second") as u32),
                    int("amount") as f32,
                );
            }
            _ => {}
        }
    }
}

/// `key=value key="quoted value"` pairs.
fn parse_keys(mut rest: &str) -> HashMap<String, String> {
    let mut keys = HashMap::new();
    loop {
        rest = rest.trim_start();
        let Some(eq) = rest.find('=') else { break };
        let key = rest[..eq].to_string();
        let after = &rest[eq + 1..];
        let (value, next) = if let Some(quoted) = after.strip_prefix('"') {
            match quoted.find('"') {
                Some(end) => (&quoted[..end], &quoted[end + 1..]),
                None => break,
            }
        } else {
            let end = after.find(' ').unwrap_or(after.len());
            (&after[..end], &after[end..])
        };
        keys.insert(key, value.to_string());
        rest = next;
    }
    keys
}

fn parse_binary(
    bytes: &[u8],
    font: &mut BitmapFont,
    line_height: &mut f32,
) -> Result<(), FontError> {
    let bad = || FontError::Malformed("truncated BMFont block".into());
    if bytes.get(3) != Some(&3) {
        return Err(FontError::Malformed(
            "unsupported BMFont binary version".into(),
        ));
    }
    let u16_at = |b: &[u8], i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    let u32_at = |b: &[u8], i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let mut pos = 4;
    while pos + 5 <= bytes.len() {
        let kind = bytes[pos];
        let size = u32_at(bytes, pos + 1) as usize;
        let block = bytes.get(pos + 5..pos + 5 + size).ok_or_else(bad)?;
        pos += 5 + size;
        match kind {
            1 if block.len() >= 14 => {
                font.size = match (u16_at(block, 0) as i16).unsigned_abs() as u32 {
                    0 => 16,
                    s => s,
                };
                font.bold = block[2] & (1 << 4) != 0;
                font.italic = block[2] & (1 << 5) != 0;
                let name = &block[14..];
                let name = name.split(|&b| b == 0).next().unwrap_or(name);
                font.face = String::from_utf8_lossy(name).into_owned();
            }
            2 if block.len() >= 4 => {
                *line_height = u16_at(block, 0) as f32;
                font.ascent = u16_at(block, 2) as f32;
            }
            3 => {
                font.pages = block
                    .split(|&b| b == 0)
                    .filter(|s| !s.is_empty())
                    .map(|s| String::from_utf8_lossy(s).into_owned())
                    .collect();
            }
            4 => {
                for c in block.as_chunks::<20>().0 {
                    let i16_at = |i: usize| u16_at(c, i) as i16 as f32;
                    let (w, h) = (i16_at(8), i16_at(10));
                    let advance = i16_at(16);
                    font.glyphs.insert(
                        u32_at(c, 0),
                        BitmapGlyph {
                            page: c[18] as u32,
                            uv: [i16_at(4), i16_at(6), w, h],
                            offset: [i16_at(12), i16_at(14)],
                            advance: if advance < 0.0 { w + 1.0 } else { advance },
                        },
                    );
                }
            }
            5 => {
                for k in block.as_chunks::<10>().0 {
                    font.kerning
                        .insert((u32_at(k, 0), u32_at(k, 4)), u16_at(k, 8) as i16 as f32);
                }
            }
            _ => {}
        }
    }
    Ok(())
}
