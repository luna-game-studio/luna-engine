//! Colour maths in Godot's `Color` arithmetic (single precision): HSV, OKHSL (Björn Ottosson's
//! `ok_color.h`), the sRGB transfer functions, HTML hex codes and the X11 colour names.
//! Colours are `[r, g, b, a]` in the UI colour space (sRGB-encoded, straight alpha).

use std::f32::consts::PI;

pub type Rgba = [f32; 4];

/// Godot's `Color::from_hsv`: hue, saturation and value 0 to 1 (hue wraps).
pub fn from_hsv(h: f32, s: f32, v: f32, a: f32) -> Rgba {
    if s == 0.0 {
        return [v, v, v, a];
    }
    let h = (h * 6.0) % 6.0;
    let i = h.floor();
    let f = h - i;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    let [r, g, b] = match i as i32 {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    };
    [r, g, b, a]
}

/// Godot's `get_h`, `get_s` and `get_v`.
pub fn hsv(c: Rgba) -> [f32; 3] {
    let [r, g, b, _] = c;
    let min = r.min(g).min(b);
    let max = r.max(g).max(b);
    let delta = max - min;
    let h = if delta == 0.0 {
        0.0
    } else {
        let h = if r == max {
            (g - b) / delta
        } else if g == max {
            2.0 + (b - r) / delta
        } else {
            4.0 + (r - g) / delta
        } / 6.0;
        if h < 0.0 { h + 1.0 } else { h }
    };
    let s = if max != 0.0 { delta / max } else { 0.0 };
    [h, s, max]
}

/// Godot's `srgb_to_linear` (alpha kept).
pub fn srgb_to_linear(c: Rgba) -> Rgba {
    let f = |x: f32| {
        if x < 0.04045 {
            x * (1.0 / 12.92)
        } else {
            ((x as f64 + 0.055) * (1.0 / (1.0 + 0.055))).powf(2.4) as f32
        }
    };
    [f(c[0]), f(c[1]), f(c[2]), c[3]]
}

/// Godot's `linear_to_srgb` (alpha kept).
pub fn linear_to_srgb(c: Rgba) -> Rgba {
    let f = |x: f32| {
        if x < 0.003_130_8 {
            12.92 * x
        } else {
            ((1.0 + 0.055) * (x.powf(1.0 / 2.4) as f64) - 0.055) as f32
        }
    };
    [f(c[0]), f(c[1]), f(c[2]), c[3]]
}

/// Godot's `get_luminance`.
pub fn luminance(c: Rgba) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// The colour with its red, green and blue inverted (Godot's `inverted`).
pub fn inverted(c: Rgba) -> Rgba {
    [1.0 - c[0], 1.0 - c[1], 1.0 - c[2], c[3]]
}

/// Godot's `Color::from_ok_hsl`, clamped to 0..1.
pub fn from_ok_hsl(h: f32, s: f32, l: f32, a: f32) -> Rgba {
    let [r, g, b] = ok::okhsl_to_srgb(h, s, l);
    [r, g, b, a].map(|x| x.clamp(0.0, 1.0))
}

/// Godot's `Color::from_ok_hsv`, clamped to 0..1.
pub fn from_ok_hsv(h: f32, s: f32, v: f32, a: f32) -> Rgba {
    let [r, g, b] = ok::okhsv_to_srgb(h, s, v);
    [r, g, b, a].map(|x| x.clamp(0.0, 1.0))
}

/// Godot's `get_ok_hsl_h`, `_s` and `_l`: NaN reads 0, the rest is clamped to 0..1.
pub fn ok_hsl(c: Rgba) -> [f32; 3] {
    let hsl = ok::srgb_to_okhsl([c[0], c[1], c[2]]);
    hsl.map(|x| if x.is_nan() { 0.0 } else { x.clamp(0.0, 1.0) })
}

/// Godot's `to_html`: lower-case hex without `#`, alpha last when `alpha`.
pub fn to_html(c: Rgba, alpha: bool) -> String {
    let n = if alpha { 4 } else { 3 };
    c[..n]
        .iter()
        .map(|&x| format!("{:02x}", ((x * 255.0).round() as i32).clamp(0, 255)))
        .collect()
}

/// Godot's `html_is_valid`: 3, 4, 6 or 8 hex digits after an optional `#`.
pub fn html_is_valid(s: &str) -> bool {
    let d = s.strip_prefix('#').unwrap_or(s);
    matches!(d.len(), 3 | 4 | 6 | 8) && d.chars().all(|c| c.is_ascii_hexdigit())
}

/// Godot's `Color::html`: `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa` (the `#` optional).
pub fn html(s: &str) -> Option<Rgba> {
    if !html_is_valid(s) {
        return None;
    }
    let d = s.strip_prefix('#').unwrap_or(s);
    let (w, max) = if d.len() <= 4 { (1, 15.0) } else { (2, 255.0) };
    let mut c = [1.0; 4];
    for (i, x) in c.iter_mut().enumerate().take(d.len() / w) {
        *x = u32::from_str_radix(&d[i * w..i * w + w], 16).ok()? as f32 / max;
    }
    Some(c)
}

/// Godot's `Color::named`: an X11 colour name, ignoring case, spaces, `-`, `_`, `'` and `.`.
pub fn named(s: &str) -> Option<Rgba> {
    let key: String = s
        .chars()
        .filter(|c| !" -_'.".contains(*c))
        .collect::<String>()
        .to_uppercase();
    NAMED.iter().find(|(n, _)| *n == key).map(|&(_, x)| hex(x))
}

/// Godot's `Color::hex`: `0xRRGGBBAA`.
pub fn hex(x: u32) -> Rgba {
    x.to_be_bytes().map(|b| b as f32 / 255.0)
}

/// Godot's `Color::from_string`: an HTML code, else a colour name, else `default`.
pub fn from_string(s: &str, default: Rgba) -> Rgba {
    html(s).or_else(|| named(s)).unwrap_or(default)
}

/// Godot's `named_colors`, names without underscores.
#[rustfmt::skip]
const NAMED: &[(&str, u32)] = &[
    ("ALICEBLUE", 0xF0F8FFFF), ("ANTIQUEWHITE", 0xFAEBD7FF), ("AQUA", 0x00FFFFFF),
    ("AQUAMARINE", 0x7FFFD4FF), ("AZURE", 0xF0FFFFFF), ("BEIGE", 0xF5F5DCFF),
    ("BISQUE", 0xFFE4C4FF), ("BLACK", 0x000000FF), ("BLANCHEDALMOND", 0xFFEBCDFF),
    ("BLUE", 0x0000FFFF), ("BLUEVIOLET", 0x8A2BE2FF), ("BROWN", 0xA52A2AFF),
    ("BURLYWOOD", 0xDEB887FF), ("CADETBLUE", 0x5F9EA0FF), ("CHARTREUSE", 0x7FFF00FF),
    ("CHOCOLATE", 0xD2691EFF), ("CORAL", 0xFF7F50FF), ("CORNFLOWERBLUE", 0x6495EDFF),
    ("CORNSILK", 0xFFF8DCFF), ("CRIMSON", 0xDC143CFF), ("CYAN", 0x00FFFFFF),
    ("DARKBLUE", 0x00008BFF), ("DARKCYAN", 0x008B8BFF), ("DARKGOLDENROD", 0xB8860BFF),
    ("DARKGRAY", 0xA9A9A9FF), ("DARKGREEN", 0x006400FF), ("DARKKHAKI", 0xBDB76BFF),
    ("DARKMAGENTA", 0x8B008BFF), ("DARKOLIVEGREEN", 0x556B2FFF), ("DARKORANGE", 0xFF8C00FF),
    ("DARKORCHID", 0x9932CCFF), ("DARKRED", 0x8B0000FF), ("DARKSALMON", 0xE9967AFF),
    ("DARKSEAGREEN", 0x8FBC8FFF), ("DARKSLATEBLUE", 0x483D8BFF), ("DARKSLATEGRAY", 0x2F4F4FFF),
    ("DARKTURQUOISE", 0x00CED1FF), ("DARKVIOLET", 0x9400D3FF), ("DEEPPINK", 0xFF1493FF),
    ("DEEPSKYBLUE", 0x00BFFFFF), ("DIMGRAY", 0x696969FF), ("DODGERBLUE", 0x1E90FFFF),
    ("FIREBRICK", 0xB22222FF), ("FLORALWHITE", 0xFFFAF0FF), ("FORESTGREEN", 0x228B22FF),
    ("FUCHSIA", 0xFF00FFFF), ("GAINSBORO", 0xDCDCDCFF), ("GHOSTWHITE", 0xF8F8FFFF),
    ("GOLD", 0xFFD700FF), ("GOLDENROD", 0xDAA520FF), ("GRAY", 0xBEBEBEFF), ("GREEN", 0x00FF00FF),
    ("GREENYELLOW", 0xADFF2FFF), ("HONEYDEW", 0xF0FFF0FF), ("HOTPINK", 0xFF69B4FF),
    ("INDIANRED", 0xCD5C5CFF), ("INDIGO", 0x4B0082FF), ("IVORY", 0xFFFFF0FF),
    ("KHAKI", 0xF0E68CFF), ("LAVENDER", 0xE6E6FAFF), ("LAVENDERBLUSH", 0xFFF0F5FF),
    ("LAWNGREEN", 0x7CFC00FF), ("LEMONCHIFFON", 0xFFFACDFF), ("LIGHTBLUE", 0xADD8E6FF),
    ("LIGHTCORAL", 0xF08080FF), ("LIGHTCYAN", 0xE0FFFFFF), ("LIGHTGOLDENROD", 0xFAFAD2FF),
    ("LIGHTGRAY", 0xD3D3D3FF), ("LIGHTGREEN", 0x90EE90FF), ("LIGHTPINK", 0xFFB6C1FF),
    ("LIGHTSALMON", 0xFFA07AFF), ("LIGHTSEAGREEN", 0x20B2AAFF), ("LIGHTSKYBLUE", 0x87CEFAFF),
    ("LIGHTSLATEGRAY", 0x778899FF), ("LIGHTSTEELBLUE", 0xB0C4DEFF), ("LIGHTYELLOW", 0xFFFFE0FF),
    ("LIME", 0x00FF00FF), ("LIMEGREEN", 0x32CD32FF), ("LINEN", 0xFAF0E6FF),
    ("MAGENTA", 0xFF00FFFF), ("MAROON", 0xB03060FF), ("MEDIUMAQUAMARINE", 0x66CDAAFF),
    ("MEDIUMBLUE", 0x0000CDFF), ("MEDIUMORCHID", 0xBA55D3FF), ("MEDIUMPURPLE", 0x9370DBFF),
    ("MEDIUMSEAGREEN", 0x3CB371FF), ("MEDIUMSLATEBLUE", 0x7B68EEFF),
    ("MEDIUMSPRINGGREEN", 0x00FA9AFF), ("MEDIUMTURQUOISE", 0x48D1CCFF),
    ("MEDIUMVIOLETRED", 0xC71585FF), ("MIDNIGHTBLUE", 0x191970FF), ("MINTCREAM", 0xF5FFFAFF),
    ("MISTYROSE", 0xFFE4E1FF), ("MOCCASIN", 0xFFE4B5FF), ("NAVAJOWHITE", 0xFFDEADFF),
    ("NAVYBLUE", 0x000080FF), ("OLDLACE", 0xFDF5E6FF), ("OLIVE", 0x808000FF),
    ("OLIVEDRAB", 0x6B8E23FF), ("ORANGE", 0xFFA500FF), ("ORANGERED", 0xFF4500FF),
    ("ORCHID", 0xDA70D6FF), ("PALEGOLDENROD", 0xEEE8AAFF), ("PALEGREEN", 0x98FB98FF),
    ("PALETURQUOISE", 0xAFEEEEFF), ("PALEVIOLETRED", 0xDB7093FF), ("PAPAYAWHIP", 0xFFEFD5FF),
    ("PEACHPUFF", 0xFFDAB9FF), ("PERU", 0xCD853FFF), ("PINK", 0xFFC0CBFF), ("PLUM", 0xDDA0DDFF),
    ("POWDERBLUE", 0xB0E0E6FF), ("PURPLE", 0xA020F0FF), ("REBECCAPURPLE", 0x663399FF),
    ("RED", 0xFF0000FF), ("ROSYBROWN", 0xBC8F8FFF), ("ROYALBLUE", 0x4169E1FF),
    ("SADDLEBROWN", 0x8B4513FF), ("SALMON", 0xFA8072FF), ("SANDYBROWN", 0xF4A460FF),
    ("SEAGREEN", 0x2E8B57FF), ("SEASHELL", 0xFFF5EEFF), ("SIENNA", 0xA0522DFF),
    ("SILVER", 0xC0C0C0FF), ("SKYBLUE", 0x87CEEBFF), ("SLATEBLUE", 0x6A5ACDFF),
    ("SLATEGRAY", 0x708090FF), ("SNOW", 0xFFFAFAFF), ("SPRINGGREEN", 0x00FF7FFF),
    ("STEELBLUE", 0x4682B4FF), ("TAN", 0xD2B48CFF), ("TEAL", 0x008080FF), ("THISTLE", 0xD8BFD8FF),
    ("TOMATO", 0xFF6347FF), ("TRANSPARENT", 0xFFFFFF00), ("TURQUOISE", 0x40E0D0FF),
    ("VIOLET", 0xEE82EEFF), ("WEBGRAY", 0x808080FF), ("WEBGREEN", 0x008000FF),
    ("WEBMAROON", 0x800000FF), ("WEBPURPLE", 0x800080FF), ("WHEAT", 0xF5DEB3FF),
    ("WHITE", 0xFFFFFFFF), ("WHITESMOKE", 0xF5F5F5FF), ("YELLOW", 0xFFFF00FF),
    ("YELLOWGREEN", 0x9ACD32FF),
];

/// Björn Ottosson's OKHSL, as Godot's `thirdparty/misc/ok_color.h`.
mod ok {
    use super::PI;

    fn srgb_transfer(a: f32) -> f32 {
        if 0.003_130_8 >= a {
            12.92 * a
        } else {
            1.055 * a.powf(0.416_666_66) - 0.055
        }
    }

    fn srgb_transfer_inv(a: f32) -> f32 {
        if 0.04045 < a {
            ((a + 0.055) / 1.055).powf(2.4)
        } else {
            a / 12.92
        }
    }

    /// The linear sRGB rows of the OKLab inverse, for red, green and blue.
    const TO_RGB: [[f32; 3]; 3] = [
        [4.076_741_7, -3.307_711_6, 0.230_969_94],
        [-1.268_438, 2.609_757_4, -0.341_319_38],
        [-0.004_196_086_3, -0.703_418_6, 1.707_614_7],
    ];

    fn dot(w: [f32; 3], v: [f32; 3]) -> f32 {
        w[0] * v[0] + w[1] * v[1] + w[2] * v[2]
    }

    fn linear_srgb_to_oklab([r, g, b]: [f32; 3]) -> [f32; 3] {
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        [
            0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
            0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        ]
    }

    /// The `l`, `m`, `s` weights of OKLab's a and b axes.
    fn k(a: f32, b: f32) -> [f32; 3] {
        [
            0.396_337_78 * a + 0.215_803_76 * b,
            -0.105_561_346 * a - 0.063_854_17 * b,
            -0.089_484_18 * a - 1.291_485_5 * b,
        ]
    }

    fn oklab_to_linear_srgb([l, a, b]: [f32; 3]) -> [f32; 3] {
        let lms = k(a, b).map(|k| (l + k).powi(3));
        TO_RGB.map(|w| dot(w, lms))
    }

    fn compute_max_saturation(a: f32, b: f32) -> f32 {
        let (c, w) = if -1.881_703_3 * a - 0.809_364_9 * b > 1.0 {
            (
                [
                    1.190_862_8,
                    1.765_767_3,
                    0.596_626_4,
                    0.755_152,
                    0.567_712_4,
                ],
                TO_RGB[0],
            )
        } else if 1.814_441_1 * a - 1.194_452_8 * b > 1.0 {
            (
                [
                    0.739_565_13,
                    -0.459_544_04,
                    0.082_854_27,
                    0.125_410_7,
                    0.145_032_04,
                ],
                TO_RGB[1],
            )
        } else {
            (
                [
                    1.357_336_5,
                    -0.009_157_99,
                    -1.151_302_1,
                    -0.505_596_06,
                    0.006_921_67,
                ],
                TO_RGB[2],
            )
        };
        let s = c[0] + c[1] * a + c[2] * b + c[3] * a * a + c[4] * a * b;
        let k = k(a, b);
        let x = k.map(|k| 1.0 + s * k);
        let lms = x.map(|x| x * x * x);
        let d1 = [0, 1, 2].map(|i| 3.0 * k[i] * x[i] * x[i]);
        let d2 = [0, 1, 2].map(|i| 6.0 * k[i] * k[i] * x[i]);
        let (f, f1, f2) = (dot(w, lms), dot(w, d1), dot(w, d2));
        s - f * f1 / (f1 * f1 - 0.5 * f * f2)
    }

    fn find_cusp(a: f32, b: f32) -> [f32; 2] {
        let s = compute_max_saturation(a, b);
        let [r, g, bl] = oklab_to_linear_srgb([1.0, s * a, s * b]);
        let l = (1.0 / r.max(g).max(bl)).cbrt();
        [l, l * s]
    }

    fn find_gamut_intersection(a: f32, b: f32, l1: f32, c1: f32, l0: f32, cusp: [f32; 2]) -> f32 {
        let [cl, cc] = cusp;
        if (l1 - l0) * cc - (cl - l0) * c1 <= 0.0 {
            return cc * l0 / (c1 * cl + cc * (l0 - l1));
        }
        let t = cc * (l0 - 1.0) / (c1 * (cl - 1.0) + cc * (l0 - l1));
        let k = k(a, b);
        let dt = k.map(|k| l1 - l0 + c1 * k);
        let (ll, c) = (l0 * (1.0 - t) + t * l1, t * c1);
        let x = k.map(|k| ll + c * k);
        let lms = x.map(|x| x * x * x);
        let d1 = [0, 1, 2].map(|i| 3.0 * dt[i] * x[i] * x[i]);
        let d2 = [0, 1, 2].map(|i| 6.0 * dt[i] * dt[i] * x[i]);
        let step = |w: [f32; 3]| {
            let (f, f1, f2) = (dot(w, lms) - 1.0, dot(w, d1), dot(w, d2));
            let u = f1 / (f1 * f1 - 0.5 * f * f2);
            if u >= 0.0 { -f * u } else { f32::MAX }
        };
        t + TO_RGB.map(step).into_iter().fold(f32::MAX, f32::min)
    }

    const K1: f32 = 0.206;
    const K2: f32 = 0.03;
    const K3: f32 = (1.0 + K1) / (1.0 + K2);

    fn toe(x: f32) -> f32 {
        0.5 * (K3 * x - K1 + ((K3 * x - K1) * (K3 * x - K1) + 4.0 * K2 * K3 * x).sqrt())
    }

    fn toe_inv(x: f32) -> f32 {
        (x * x + K1 * x) / (K3 * (x + K2))
    }

    fn st_mid(a: f32, b: f32) -> [f32; 2] {
        let s = 0.115_169_93
            + 1.0
                / (7.447_789_7
                    + 4.159_012_4 * b
                    + a * (-2.195_573_5
                        + 1.751_984 * b
                        + a * (-2.137_049_4 - 10.023_01 * b
                            + a * (-4.248_945_7 + 5.387_708 * b + 4.698_91 * a))));
        let t = 0.112_396_42
            + 1.0
                / (1.613_203_2 - 0.681_243_8 * b
                    + a * (0.403_706_12
                        + 0.901_481_2 * b
                        + a * (-0.270_879_43
                            + 0.612_239_9 * b
                            + a * (0.002_992_15 - 0.453_995_68 * b - 0.146_618_72 * a))));
        [s, t]
    }

    /// `C_0`, `C_mid` and `C_max` at lightness `l` along hue `(a, b)`.
    fn cs(l: f32, a: f32, b: f32) -> [f32; 3] {
        let cusp = find_cusp(a, b);
        let c_max = find_gamut_intersection(a, b, l, 1.0, l, cusp);
        let st_max = [cusp[1] / cusp[0], cusp[1] / (1.0 - cusp[0])];
        let k = c_max / (l * st_max[0]).min((1.0 - l) * st_max[1]);
        let [sm, tm] = st_mid(a, b);
        let (ca, cb) = (l * sm, (1.0 - l) * tm);
        let c_mid = 0.9 * k * (1.0 / (1.0 / ca.powi(4) + 1.0 / cb.powi(4))).sqrt().sqrt();
        let (ca, cb) = (l * 0.4, (1.0 - l) * 0.8);
        let c_0 = (1.0 / (1.0 / (ca * ca) + 1.0 / (cb * cb))).sqrt();
        [c_0, c_mid, c_max]
    }

    const MID: f32 = 0.8;
    const MID_INV: f32 = 1.25;

    pub fn okhsl_to_srgb(h: f32, s: f32, l: f32) -> [f32; 3] {
        if l == 1.0 {
            return [1.0; 3];
        } else if l == 0.0 {
            return [0.0; 3];
        }
        let (a, b) = ((2.0 * PI * h).cos(), (2.0 * PI * h).sin());
        let ll = toe_inv(l);
        let [c0, cmid, cmax] = cs(ll, a, b);
        let c = if s < MID {
            let t = MID_INV * s;
            let k1 = MID * c0;
            let k2 = 1.0 - k1 / cmid;
            t * k1 / (1.0 - k2 * t)
        } else {
            let t = (s - MID) / (1.0 - MID);
            let k1 = (1.0 - MID) * cmid * cmid * MID_INV * MID_INV / c0;
            let k2 = 1.0 - k1 / (cmax - cmid);
            cmid + t * k1 / (1.0 - k2 * t)
        };
        oklab_to_linear_srgb([ll, c * a, c * b]).map(srgb_transfer)
    }

    pub fn okhsv_to_srgb(h: f32, s: f32, v: f32) -> [f32; 3] {
        if v == 0.0 {
            return [0.0; 3];
        }
        let (a, b) = ((2.0 * PI * h).cos(), (2.0 * PI * h).sin());
        let cusp = find_cusp(a, b);
        let (s_max, t_max) = (cusp[1] / cusp[0], cusp[1] / (1.0 - cusp[0]));
        let s0 = 0.5;
        let k = 1.0 - s0 / s_max;
        let l_v = 1.0 - s * s0 / (s0 + t_max - t_max * k * s);
        let c_v = s * t_max * s0 / (s0 + t_max - t_max * k * s);
        let (mut l, mut c) = (v * l_v, v * c_v);
        let l_vt = toe_inv(l_v);
        let c_vt = c_v * l_vt / l_v;
        let l_new = toe_inv(l);
        c = c * l_new / l;
        l = l_new;
        let scale = oklab_to_linear_srgb([l_vt, a * c_vt, b * c_vt]);
        let scale_l = (1.0 / scale[0].max(scale[1]).max(scale[2].max(0.0))).cbrt();
        let (l, c) = (l * scale_l, c * scale_l);
        oklab_to_linear_srgb([l, c * a, c * b]).map(srgb_transfer)
    }

    pub fn srgb_to_okhsl(rgb: [f32; 3]) -> [f32; 3] {
        if rgb == [0.0; 3] {
            return [0.0; 3];
        }
        let [ll, la, lb] = linear_srgb_to_oklab(rgb.map(srgb_transfer_inv));
        let c = (la * la + lb * lb).sqrt();
        let (a, b) = (la / c, lb / c);
        let h = 0.5 + 0.5 * (-lb).atan2(-la) / PI;
        let [c0, cmid, cmax] = cs(ll, a, b);
        let s = if c < cmid {
            let k1 = MID * c0;
            let k2 = 1.0 - k1 / cmid;
            c / (k1 + k2 * c) * MID
        } else {
            let k1 = (1.0 - MID) * cmid * cmid * MID_INV * MID_INV / c0;
            let k2 = 1.0 - k1 / (cmax - cmid);
            let t = (c - cmid) / (k1 + k2 * (c - cmid));
            MID + (1.0 - MID) * t
        };
        [h, s, toe(ll)]
    }
}
