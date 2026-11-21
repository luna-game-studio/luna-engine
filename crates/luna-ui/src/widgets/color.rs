//! Björn Ottosson's OKHSV conversion as used by Godot's rainbow text effect.

use std::f32::consts::PI;

/// Godot's `Color::from_ok_hsv`, clamped to 0..1.
pub(super) fn from_ok_hsv(h: f32, s: f32, v: f32, a: f32) -> [f32; 4] {
    let [r, g, b] = okhsv_to_srgb(h, s, v);
    [r, g, b, a].map(|x| x.clamp(0.0, 1.0))
}

fn srgb_transfer(a: f32) -> f32 {
    if 0.003_130_8 >= a {
        12.92 * a
    } else {
        1.055 * a.powf(0.416_666_66) - 0.055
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

const K1: f32 = 0.206;
const K2: f32 = 0.03;
const K3: f32 = (1.0 + K1) / (1.0 + K2);

fn toe_inv(x: f32) -> f32 {
    (x * x + K1 * x) / (K3 * (x + K2))
}

fn okhsv_to_srgb(h: f32, s: f32, v: f32) -> [f32; 3] {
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
