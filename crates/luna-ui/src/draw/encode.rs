//! Encoding named drawing commands for scripts and C through the Rust draw list.

use luna_abi::status;
use luna_ecs::{Entity, Registry};
use serde::Deserialize;
use serde_json::Value;

use super::{AxisMode, DrawList, Gradient};

type Point = [f32; 2];
type Rect = [f32; 4];
type Color = [f32; 4];

pub(crate) const MAX_REQUEST_BYTES: u32 = 1 << 20;

#[derive(Deserialize)]
#[serde(untagged)]
enum DrawEntity {
    Number(u64),
    Text(String),
}

impl DrawEntity {
    fn resolve(self, registry: &Registry) -> Result<Entity, i32> {
        let bits = match self {
            Self::Number(bits) => bits,
            Self::Text(text) => text.parse().map_err(|_| status::INVALID)?,
        };
        Entity::from_bits(bits)
            .filter(|&entity| registry.contains(entity))
            .ok_or(status::NOT_FOUND)
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    SetTransform {
        matrix: [f32; 6],
    },
    SetTransformParts {
        offset: Point,
        rotation: f32,
        scale: Point,
    },
    Rect {
        rect: Rect,
        color: Color,
        filled: bool,
        width: f32,
        aa: bool,
    },
    Line {
        from: Point,
        to: Point,
        color: Color,
        width: f32,
        aa: bool,
    },
    DashedLine {
        from: Point,
        to: Point,
        color: Color,
        width: f32,
        dash: f32,
        aligned: bool,
        aa: bool,
    },
    Polyline {
        points: Vec<Point>,
        colors: Vec<Color>,
        width: f32,
        aa: bool,
    },
    Multiline {
        points: Vec<Point>,
        colors: Vec<Color>,
        width: f32,
        aa: bool,
    },
    Polygon {
        points: Vec<Point>,
        colors: Vec<Color>,
        #[serde(default)]
        uvs: Vec<Point>,
        texture: Option<DrawEntity>,
    },
    Primitive {
        points: Vec<Point>,
        colors: Vec<Color>,
        #[serde(default)]
        uvs: Vec<Point>,
        texture: Option<DrawEntity>,
    },
    Circle {
        center: Point,
        radius: f32,
        color: Color,
        filled: bool,
        width: f32,
        aa: bool,
    },
    Arc {
        center: Point,
        radius: f32,
        start: f32,
        end: f32,
        point_count: u32,
        color: Color,
        width: f32,
        aa: bool,
    },
    Texture {
        texture: DrawEntity,
        position: Point,
        modulate: Color,
    },
    TextureRect {
        texture: DrawEntity,
        rect: Rect,
        tile: bool,
        modulate: Color,
        transpose: bool,
    },
    TextureRectRegion {
        texture: DrawEntity,
        rect: Rect,
        src: Rect,
        modulate: Color,
        transpose: bool,
        clip_uv: bool,
    },
    MsdfTextureRectRegion {
        texture: DrawEntity,
        rect: Rect,
        src: Rect,
        modulate: Color,
        outline: f32,
        pixel_range: f32,
        scale: f32,
    },
    LcdTextureRectRegion {
        texture: DrawEntity,
        rect: Rect,
        src: Rect,
        modulate: Color,
    },
    RoundedBox {
        rect: Rect,
        radii: Rect,
        borders: Rect,
        fill: Color,
        border: Color,
        draw_center: bool,
        aa: bool,
    },
    Shadow {
        rect: Rect,
        radii: Rect,
        color: Color,
        size: f32,
    },
    NinePatch {
        texture: DrawEntity,
        rect: Rect,
        src: Rect,
        margins: Rect,
        modulate: Color,
        axis: [AxisMode; 2],
        draw_center: bool,
    },
    Gradient {
        shape: Gradient,
        rect: Rect,
        params: [f32; 4],
        from: Color,
        to: Color,
    },
    Glyph {
        texture: DrawEntity,
        rect: Rect,
        src: Rect,
        color: Color,
    },
    StyleBox {
        style_box: DrawEntity,
        rect: Rect,
    },
}

pub(super) fn encode(registry: &Registry, bytes: &[u8]) -> Result<DrawList, i32> {
    if bytes.len() > MAX_REQUEST_BYTES as usize {
        return Err(status::INVALID);
    }
    let commands: Value = serde_json::from_slice(bytes).map_err(|_| status::INVALID)?;
    if !finite(&commands) {
        return Err(status::INVALID);
    }
    let commands: Vec<Command> = serde_json::from_value(commands).map_err(|_| status::INVALID)?;
    let mut list = DrawList::new();
    for command in commands {
        command.append(registry, &mut list)?;
    }
    Ok(list)
}

fn finite(value: &Value) -> bool {
    match value {
        Value::Number(n) => n.as_f64().is_some_and(|n| (n as f32).is_finite()),
        Value::Array(a) => a.iter().all(finite),
        Value::Object(o) => o.values().all(finite),
        _ => true,
    }
}

fn check_points(
    points: &[Point],
    colors: &[Color],
    uvs: &[Point],
    color_count: usize,
) -> Result<(), i32> {
    // Two header and three count words precede the point, color and texture coordinate arrays.
    let words = 5 + 2 * points.len() + 4 * colors.len() + 2 * uvs.len();
    if words > usize::from(u16::MAX)
        || (colors.len() > 1 && colors.len() != color_count)
        || (!uvs.is_empty() && uvs.len() != points.len())
    {
        return Err(status::INVALID);
    }
    Ok(())
}

impl Command {
    fn append(self, registry: &Registry, list: &mut DrawList) -> Result<(), i32> {
        match self {
            Self::SetTransform { matrix } => {
                list.set_transform(matrix);
            }
            Self::SetTransformParts {
                offset,
                rotation,
                scale,
            } => {
                list.set_transform_parts(offset, rotation, scale);
            }
            Self::Rect {
                rect,
                color,
                filled,
                width,
                aa,
            } => {
                list.rect(rect, color, filled, width, aa);
            }
            Self::Line {
                from,
                to,
                color,
                width,
                aa,
            } => {
                list.line(from, to, color, width, aa);
            }
            Self::DashedLine {
                from,
                to,
                color,
                width,
                dash,
                aligned,
                aa,
            } => {
                let [dx, dy] = [to[0] - from[0], to[1] - from[1]];
                let length = (dx * dx + dy * dy).sqrt();
                if dash > 0.0 && length / dash > f32::from(u16::MAX) {
                    return Err(status::INVALID);
                }
                list.dashed_line(from, to, color, width, dash, aligned, aa);
            }
            Self::Polyline {
                points,
                colors,
                width,
                aa,
            } => {
                check_points(&points, &colors, &[], points.len())?;
                list.polyline(&points, &colors, width, aa);
            }
            Self::Multiline {
                points,
                colors,
                width,
                aa,
            } => {
                if !points.len().is_multiple_of(2) {
                    return Err(status::INVALID);
                }
                check_points(&points, &colors, &[], points.len() / 2)?;
                list.multiline(&points, &colors, width, aa);
            }
            Self::Polygon {
                points,
                colors,
                uvs,
                texture,
            } => {
                check_points(&points, &colors, &uvs, points.len())?;
                let texture = texture.map(|e| e.resolve(registry)).transpose()?;
                list.polygon(&points, &colors, &uvs, texture);
            }
            Self::Primitive {
                points,
                colors,
                uvs,
                texture,
            } => {
                if !(1..=4).contains(&points.len()) {
                    return Err(status::INVALID);
                }
                check_points(&points, &colors, &uvs, points.len())?;
                let texture = texture.map(|e| e.resolve(registry)).transpose()?;
                list.primitive(&points, &colors, &uvs, texture);
            }
            Self::Circle {
                center,
                radius,
                color,
                filled,
                width,
                aa,
            } => {
                list.circle(center, radius, color, filled, width, aa);
            }
            Self::Arc {
                center,
                radius,
                start,
                end,
                point_count,
                color,
                width,
                aa,
            } => {
                if point_count > u32::from(u16::MAX) {
                    return Err(status::INVALID);
                }
                list.arc(center, radius, start, end, point_count, color, width, aa);
            }
            Self::Texture {
                texture,
                position,
                modulate,
            } => {
                list.texture(texture.resolve(registry)?, position, modulate);
            }
            Self::TextureRect {
                texture,
                rect,
                tile,
                modulate,
                transpose,
            } => {
                list.texture_rect(texture.resolve(registry)?, rect, tile, modulate, transpose);
            }
            Self::TextureRectRegion {
                texture,
                rect,
                src,
                modulate,
                transpose,
                clip_uv,
            } => {
                list.texture_rect_region(
                    texture.resolve(registry)?,
                    rect,
                    src,
                    modulate,
                    transpose,
                    clip_uv,
                );
            }
            Self::MsdfTextureRectRegion {
                texture,
                rect,
                src,
                modulate,
                outline,
                pixel_range,
                scale,
            } => {
                list.msdf_texture_rect_region(
                    texture.resolve(registry)?,
                    rect,
                    src,
                    modulate,
                    outline,
                    pixel_range,
                    scale,
                );
            }
            Self::LcdTextureRectRegion {
                texture,
                rect,
                src,
                modulate,
            } => {
                list.lcd_texture_rect_region(texture.resolve(registry)?, rect, src, modulate);
            }
            Self::RoundedBox {
                rect,
                radii,
                borders,
                fill,
                border,
                draw_center,
                aa,
            } => {
                list.rounded_box(rect, radii, borders, fill, border, draw_center, aa);
            }
            Self::Shadow {
                rect,
                radii,
                color,
                size,
            } => {
                list.shadow(rect, radii, color, size);
            }
            Self::NinePatch {
                texture,
                rect,
                src,
                margins,
                modulate,
                axis,
                draw_center,
            } => {
                list.nine_patch(
                    texture.resolve(registry)?,
                    rect,
                    src,
                    margins,
                    modulate,
                    axis,
                    draw_center,
                );
            }
            Self::Gradient {
                shape,
                rect,
                params,
                from,
                to,
            } => {
                list.gradient(shape, rect, params, from, to);
            }
            Self::Glyph {
                texture,
                rect,
                src,
                color,
            } => {
                list.glyph(texture.resolve(registry)?, rect, src, color);
            }
            Self::StyleBox { style_box, rect } => {
                list.style_box(style_box.resolve(registry)?, rect);
            }
        }
        Ok(())
    }
}
