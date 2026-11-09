//! The colour editor: colour maths (Godot's `Color`), the colour picker (Godot's
//! `test_color_picker.cpp`), its modes, shapes, text field, swatches, eyedropper and the colour
//! picker button.

use luna_ui::widgets::color::*;

#[track_caller]
fn near(got: [f32; 4], want: [f32; 4], eps: f32) {
    for i in 0..4 {
        assert!(
            (got[i] - want[i]).abs() <= eps,
            "channel {i}: got {got:?}, want {want:?}"
        );
    }
}

#[test]
fn hsv_converts_both_ways_through_the_six_hue_sectors() {
    near(from_hsv(0.0, 1.0, 1.0, 1.0), [1.0, 0.0, 0.0, 1.0], 1e-6);
    near(
        from_hsv(1.0 / 3.0, 1.0, 1.0, 0.5),
        [0.0, 1.0, 0.0, 0.5],
        1e-6,
    );
    near(from_hsv(0.5, 0.5, 1.0, 1.0), [0.5, 1.0, 1.0, 1.0], 1e-6);
    near(
        from_hsv(0.75, 0.0, 0.25, 1.0),
        [0.25, 0.25, 0.25, 1.0],
        1e-6,
    );
    let [h, s, v] = hsv([1.0, 0.5, 0.0, 1.0]);
    assert!((h - 30.0 / 360.0).abs() < 1e-6 && s == 1.0 && v == 1.0);
    assert_eq!(hsv([0.5, 0.5, 0.5, 1.0]), [0.0, 0.0, 0.5]);
    assert_eq!(hsv([0.0; 4]), [0.0, 0.0, 0.0]);
}

#[test]
fn the_srgb_transfer_functions_invert_each_other_and_keep_alpha() {
    let l = srgb_to_linear([0.5, 0.0, 1.0, 0.5]);
    near(l, [0.214_041, 0.0, 1.0, 0.5], 1e-5);
    near(linear_to_srgb(l), [0.5, 0.0, 1.0, 0.5], 1e-5);
}

#[test]
fn okhsl_matches_the_reference_for_red_and_round_trips() {
    let [h, s, l] = ok_hsl([1.0, 0.0, 0.0, 1.0]);
    assert!((h * 360.0 - 29.23).abs() < 0.1, "hue {}", h * 360.0);
    assert!((s - 1.0).abs() < 1e-2, "saturation {s}");
    assert!((l - 0.568).abs() < 1e-2, "lightness {l}");
    let c = [0.2, 0.6, 0.4, 0.7];
    let [h, s, l] = ok_hsl(c);
    near(from_ok_hsl(h, s, l, 0.7), c, 1e-3);
    assert_eq!(from_ok_hsl(0.3, 0.5, 1.0, 1.0), [1.0, 1.0, 1.0, 1.0]);
    assert_eq!(from_ok_hsl(0.3, 0.5, 0.0, 1.0), [0.0, 0.0, 0.0, 1.0]);
    // Grey has no hue: Godot reads 0.
    assert_eq!(ok_hsl([1.0, 1.0, 1.0, 1.0])[0], 0.0);
}

#[test]
fn html_codes_print_lower_case_and_parse_three_four_six_or_eight_digits() {
    assert_eq!(to_html([1.0, 0.0, 0.0, 1.0], false), "ff0000");
    assert_eq!(to_html([1.0, 0.0, 0.0, 0.5], true), "ff000080");
    assert_eq!(to_html([1.5, -1.0, 0.2, 1.0], false), "ff0033");
    assert_eq!(html("#f00"), Some([1.0, 0.0, 0.0, 1.0]));
    near(html("f008").unwrap(), [1.0, 0.0, 0.0, 8.0 / 15.0], 1e-6);
    near(html("#3366CC").unwrap(), [0.2, 0.4, 0.8, 1.0], 1e-6);
    near(
        html("ff000080").unwrap(),
        [1.0, 0.0, 0.0, 128.0 / 255.0],
        1e-6,
    );
    assert!(html_is_valid("#abc"));
    assert!(!html_is_valid("#12345"));
    assert!(!html_is_valid("#ggg"));
    assert_eq!(html("xyz"), None);
}

#[test]
fn named_colours_ignore_case_spaces_and_underscores() {
    near(
        named("Dark Blue").unwrap(),
        [0.0, 0.0, 139.0 / 255.0, 1.0],
        1e-6,
    );
    near(
        named("forest_green").unwrap(),
        [34.0 / 255.0, 139.0 / 255.0, 34.0 / 255.0, 1.0],
        1e-6,
    );
    assert_eq!(named("transparent").unwrap()[3], 0.0);
    assert_eq!(named("nope"), None);
    let d = [0.1, 0.2, 0.3, 0.4];
    assert_eq!(from_string("red", d), [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(from_string("#0f0", d), [0.0, 1.0, 0.0, 1.0]);
    assert_eq!(from_string("zz", d), d);
}
