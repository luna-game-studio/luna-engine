//! The post-process settings fold: volumes blended into one block per view, no GPU needed.

use glam::{Affine3A, Vec3};
use luna_ecs::{Entity, Registry};
use luna_renderer::{PostFxSettings, PostFxVolume, adapt_exposure, post_fx_at, target_exposure};
use luna_scene::GlobalTransform;

/// A volume entity at `at` (an unrotated, unscaled pose unless `scale` says otherwise).
fn volume(
    registry: &mut Registry,
    at: [f32; 3],
    scale: f32,
    volume: PostFxVolume,
    settings: PostFxSettings,
) -> Entity {
    let pose = Affine3A::from_scale_rotation_translation(
        Vec3::splat(scale),
        Default::default(),
        Vec3::from_array(at),
    );
    registry.spawn((GlobalTransform::from_affine(pose), volume, settings))
}

/// A box volume whose box is `half` big, unbounded unless `bounded`.
fn box_volume(
    half: f32,
    priority: i32,
    blend_radius: f32,
    blend_weight: f32,
    bounded: bool,
) -> PostFxVolume {
    PostFxVolume {
        half_extents: [half; 3],
        priority,
        blend_radius,
        blend_weight,
        bounded,
    }
}

/// A settings block that sets only saturation, to `value`.
fn saturation(value: f32) -> PostFxSettings {
    PostFxSettings {
        saturation: value,
        ..PostFxSettings::overriding(&[PostFxSettings::SATURATION])
    }
}

/// Put the renderer's defaults on its singleton.
fn set_defaults(registry: &mut Registry, defaults: PostFxSettings) {
    let singleton = registry.singleton("luna.renderer");
    registry.insert(singleton, (defaults,));
}

#[test]
fn a_registry_without_volumes_renders_with_the_defaults() {
    let mut registry = Registry::new();
    let defaults = PostFxSettings {
        bloom_intensity: 2.0,
        saturation: 0.75,
        ..PostFxSettings::NEUTRAL
    };
    set_defaults(&mut registry, defaults);
    let (resolved, blended) = post_fx_at(&mut registry, [0.0; 3]);
    assert_eq!(resolved, defaults);
    assert_eq!(blended, 0);
}

#[test]
fn a_registry_without_settings_renders_with_the_default_block() {
    let mut registry = Registry::new();
    let (resolved, _) = post_fx_at(&mut registry, [0.0; 3]);
    assert_eq!(resolved, PostFxSettings::default());
}

#[test]
fn a_volume_changes_only_the_settings_it_marks() {
    let mut registry = Registry::new();
    set_defaults(
        &mut registry,
        PostFxSettings {
            bloom_intensity: 2.0,
            saturation: 1.0,
            ..PostFxSettings::NEUTRAL
        },
    );
    // Marks saturation only: the bloom default survives.
    volume(
        &mut registry,
        [0.0; 3],
        1.0,
        box_volume(10.0, 0, 0.0, 1.0, false),
        saturation(0.25),
    );
    let (resolved, blended) = post_fx_at(&mut registry, [0.0; 3]);
    assert_eq!(resolved.saturation, 0.25);
    assert_eq!(
        resolved.bloom_intensity, 2.0,
        "an unmarked field keeps the default"
    );
    assert_eq!(blended, 1);
}

#[test]
fn a_bounded_volume_reaches_only_a_camera_inside_it() {
    let mut registry = Registry::new();
    volume(
        &mut registry,
        [0.0; 3],
        1.0,
        box_volume(1.0, 0, 0.0, 1.0, true),
        saturation(0.0),
    );
    let outside = post_fx_at(&mut registry, [5.0, 0.0, 0.0]);
    assert_eq!(outside.0.saturation, 1.0, "outside: the defaults");
    assert_eq!(outside.1, 0);
    let inside = post_fx_at(&mut registry, [0.5, 0.5, 0.5]);
    assert_eq!(inside.0.saturation, 0.0, "inside: the volume");
    assert_eq!(inside.1, 1);
}

#[test]
fn the_blend_radius_fades_a_volume_in_from_outside_its_box() {
    let mut registry = Registry::new();
    // Box to x = 1, blending to x = 1 + 4.
    volume(
        &mut registry,
        [0.0; 3],
        1.0,
        box_volume(1.0, 0, 4.0, 1.0, true),
        saturation(0.0),
    );
    // Deep inside: full weight.
    assert_eq!(post_fx_at(&mut registry, [0.0; 3]).0.saturation, 0.0);
    // Halfway through the radius: distance 2, weight 0.5, saturation halfway from 1 to 0.
    assert_eq!(post_fx_at(&mut registry, [3.0, 0.0, 0.0]).0.saturation, 0.5);
    // Past the radius: not collected.
    let far = post_fx_at(&mut registry, [5.0, 0.0, 0.0]);
    assert_eq!(far.0.saturation, 1.0);
    assert_eq!(far.1, 0);
}

#[test]
fn a_default_volume_fades_in_over_the_last_meter_outside_its_box() {
    let mut registry = Registry::new();
    // The default box reaches x = 10.
    volume(
        &mut registry,
        [0.0; 3],
        1.0,
        PostFxVolume::default(),
        saturation(0.0),
    );
    assert_eq!(post_fx_at(&mut registry, [9.0, 0.0, 0.0]).0.saturation, 0.0);
    // Half a meter outside: half the weight.
    assert_eq!(
        post_fx_at(&mut registry, [10.5, 0.0, 0.0]).0.saturation,
        0.5
    );
    // Two meters outside it is not reached at all.
    let outside = post_fx_at(&mut registry, [12.0, 0.0, 0.0]);
    assert_eq!(outside.0.saturation, 1.0);
    assert_eq!(outside.1, 0);
}

#[test]
fn a_bounded_volume_measures_the_distance_along_its_own_axes() {
    let mut registry = Registry::new();
    let mut box_volume = box_volume(1.0, 0, 4.0, 1.0, true);
    box_volume.half_extents = [4.0, 1.0, 1.0];
    volume(&mut registry, [0.0; 3], 1.0, box_volume, saturation(0.0));
    // 5 units along x is 1 outside the box's long axis: weight 1 - 1/4.
    assert_eq!(
        post_fx_at(&mut registry, [5.0, 0.0, 0.0]).0.saturation,
        0.25
    );
    // 5 units along y is 4 outside the box's short axis: not collected.
    assert_eq!(post_fx_at(&mut registry, [0.0, 5.0, 0.0]).0.saturation, 1.0);
}

#[test]
fn a_scaled_volume_scales_its_box_and_its_blend_radius() {
    let mut registry = Registry::new();
    // Half extent 1 scaled by 3 is a box to x = 3, blending 4 further out in world units.
    volume(
        &mut registry,
        [0.0; 3],
        3.0,
        box_volume(1.0, 0, 4.0, 1.0, true),
        saturation(0.0),
    );
    assert_eq!(
        post_fx_at(&mut registry, [2.0, 0.0, 0.0]).0.saturation,
        0.0,
        "inside"
    );
    let half_way = post_fx_at(&mut registry, [5.0, 0.0, 0.0]).0.saturation;
    assert!(
        (half_way - 0.5).abs() < 1e-5,
        "2 into the radius: {half_way}"
    );
}

/// A unit box volume blending 4 m out, scaled by `scale` along its own axes.
fn stretched_volume(registry: &mut Registry, scale: [f32; 3]) {
    let pose = Affine3A::from_scale_rotation_translation(
        Vec3::from_array(scale),
        Default::default(),
        Vec3::ZERO,
    );
    registry.spawn((
        GlobalTransform::from_affine(pose),
        box_volume(1.0, 0, 4.0, 1.0, true),
        saturation(0.0),
    ));
}

#[test]
fn the_blend_radius_of_a_stretched_volume_is_in_meters_along_every_axis() {
    let mut registry = Registry::new();
    // Four times as long as it is wide: a box to x = 4 and to y = 1, blending 4 m further out.
    stretched_volume(&mut registry, [4.0, 1.0, 1.0]);
    let along = post_fx_at(&mut registry, [6.0, 0.0, 0.0]).0.saturation;
    assert!((along - 0.5).abs() < 1e-5, "2 m past the long end: {along}");
    let across = post_fx_at(&mut registry, [0.0, 3.0, 0.0]).0.saturation;
    assert!(
        (across - 0.5).abs() < 1e-5,
        "2 m past the short side: {across}"
    );
}

#[test]
fn a_volume_scaled_to_nothing_applies_nowhere() {
    let mut registry = Registry::new();
    stretched_volume(&mut registry, [1.0, 0.0, 1.0]);
    for eye in [[0.0; 3], [0.5, 0.0, 0.5], [30.0, 0.0, 0.0]] {
        let (resolved, blended) = post_fx_at(&mut registry, eye);
        assert_eq!(resolved.saturation, 1.0, "at {eye:?}");
        assert_eq!(blended, 0, "at {eye:?}");
    }
}

#[test]
fn the_blend_weight_scales_what_a_volume_does() {
    let mut registry = Registry::new();
    volume(
        &mut registry,
        [0.0; 3],
        1.0,
        box_volume(1.0, 0, 0.0, 0.5, true),
        saturation(0.0),
    );
    assert_eq!(post_fx_at(&mut registry, [0.0; 3]).0.saturation, 0.5);
    volume(
        &mut registry,
        [0.0; 3],
        1.0,
        box_volume(1.0, 0, 0.0, 0.0, true),
        saturation(0.0),
    );
    let (resolved, blended) = post_fx_at(&mut registry, [0.0; 3]);
    assert_eq!(
        resolved.saturation, 0.5,
        "a volume at weight 0 adds nothing"
    );
    assert_eq!(blended, 1, "and is not counted");
}

#[test]
fn a_higher_priority_volume_applies_later() {
    let mut registry = Registry::new();
    let low = box_volume(10.0, 0, 0.0, 1.0, false);
    let high = box_volume(10.0, 1, 0.0, 0.5, false);
    // Added in the order that would win if insertion order mattered.
    volume(&mut registry, [0.0; 3], 1.0, high, saturation(1.0));
    volume(&mut registry, [0.0; 3], 1.0, low, saturation(0.0));
    // The low priority one first takes saturation to 0, then priority 1 blends half of the way
    // back to 1.
    assert_eq!(post_fx_at(&mut registry, [0.0; 3]).0.saturation, 0.5);
    assert_eq!(post_fx_at(&mut registry, [0.0; 3]).1, 2);
}

#[test]
fn the_smaller_volume_wins_at_equal_priority() {
    let mut registry = Registry::new();
    volume(
        &mut registry,
        [0.0; 3],
        1.0,
        box_volume(1.0, 0, 0.0, 1.0, false),
        saturation(1.0),
    );
    volume(
        &mut registry,
        [0.0; 3],
        1.0,
        box_volume(20.0, 0, 0.0, 1.0, false),
        saturation(0.0),
    );
    assert_eq!(
        post_fx_at(&mut registry, [0.0; 3]).0.saturation,
        1.0,
        "the smaller box applies later, so it wins"
    );
}

#[test]
fn the_order_of_equal_volumes_is_their_entity_order() {
    let mut registry = Registry::new();
    let a = volume(
        &mut registry,
        [0.0; 3],
        1.0,
        box_volume(10.0, 0, 0.0, 1.0, false),
        saturation(0.0),
    );
    let b = volume(
        &mut registry,
        [0.0; 3],
        1.0,
        box_volume(10.0, 0, 0.0, 1.0, false),
        saturation(1.0),
    );
    assert!(a < b);
    let first = post_fx_at(&mut registry, [0.0; 3]).0.saturation;
    // Same two volumes, added the other way round: the later entity still applies last.
    let mut other = Registry::new();
    volume(
        &mut other,
        [0.0; 3],
        1.0,
        box_volume(10.0, 0, 0.0, 1.0, false),
        saturation(1.0),
    );
    volume(
        &mut other,
        [0.0; 3],
        1.0,
        box_volume(10.0, 0, 0.0, 1.0, false),
        saturation(0.0),
    );
    assert_eq!(first, 1.0);
    assert_eq!(post_fx_at(&mut other, [0.0; 3]).0.saturation, 0.0);
}

#[test]
fn a_tone_mapping_mode_switches_at_half_weight() {
    let mut registry = Registry::new();
    assert_eq!(
        PostFxSettings::NEUTRAL.tonemap,
        0,
        "ACES is the default mode"
    );
    let mut settings = PostFxSettings::overriding(&[PostFxSettings::TONEMAP]);
    settings.tonemap = 1;
    volume(
        &mut registry,
        [0.0; 3],
        1.0,
        box_volume(1.0, 0, 0.0, 0.4, true),
        settings,
    );
    assert_eq!(
        post_fx_at(&mut registry, [0.0; 3]).0.tonemap,
        0,
        "below half: the default mode"
    );
    volume(
        &mut registry,
        [0.0; 3],
        1.0,
        box_volume(1.0, 0, 0.0, 0.6, true),
        settings,
    );
    assert_eq!(
        post_fx_at(&mut registry, [0.0; 3]).0.tonemap,
        1,
        "at half: the volume's mode"
    );
}

#[test]
fn a_volume_switches_the_grading_table_and_blends_its_weight() {
    // The table cannot blend: a volume that reaches the view at all replaces it, and the weight,
    // an amount, fades it in with the volume.
    let mut registry = Registry::new();
    let table = registry.spawn_empty();
    let mut settings = PostFxSettings::overriding(&[
        PostFxSettings::GRADING_LUT,
        PostFxSettings::GRADING_LUT_WEIGHT,
    ]);
    settings.grading_lut = Some(table);
    settings.grading_lut_weight = 1.0;
    assert_eq!(
        PostFxSettings::NEUTRAL.grading_lut,
        None,
        "no table by default"
    );
    assert_eq!(PostFxSettings::NEUTRAL.grading_lut_weight, 0.0);
    for weight in [0.25, 0.75] {
        let mut registry = Registry::new();
        volume(
            &mut registry,
            [0.0; 3],
            1.0,
            box_volume(1.0, 0, 0.0, weight, true),
            settings,
        );
        let resolved = post_fx_at(&mut registry, [0.0; 3]).0;
        assert_eq!(resolved.grading_lut, Some(table), "at weight {weight}");
        assert_eq!(resolved.grading_lut_weight, weight, "at weight {weight}");
    }
    // A volume out of reach leaves the defaults' table where it was.
    volume(
        &mut registry,
        [100.0, 0.0, 0.0],
        1.0,
        box_volume(1.0, 0, 0.0, 1.0, true),
        settings,
    );
    assert_eq!(post_fx_at(&mut registry, [0.0; 3]).0.grading_lut, None);
}

#[test]
fn eye_adaptation_fades_in_with_a_volumes_weight() {
    // How much of the adapted exposure a view takes is an amount: a volume a quarter of the way
    // in brings a quarter of it, instead of nothing below half weight and all of it from there.
    let mut settings = PostFxSettings::overriding(&[PostFxSettings::AUTO_EXPOSURE]);
    settings.auto_exposure = 1.0;
    for weight in [0.25, 0.5, 0.75] {
        let mut registry = Registry::new();
        volume(
            &mut registry,
            [0.0; 3],
            1.0,
            box_volume(1.0, 0, 0.0, weight, true),
            settings,
        );
        let amount = post_fx_at(&mut registry, [0.0; 3]).0.auto_exposure;
        assert_eq!(amount, weight, "at weight {weight}");
    }
}

#[test]
fn a_volume_that_is_gone_stops_mattering() {
    let mut registry = Registry::new();
    let e = volume(
        &mut registry,
        [0.0; 3],
        1.0,
        box_volume(10.0, 0, 0.0, 1.0, false),
        saturation(0.0),
    );
    assert_eq!(post_fx_at(&mut registry, [0.0; 3]).0.saturation, 0.0);
    registry.despawn(e);
    let (resolved, blended) = post_fx_at(&mut registry, [0.0; 3]);
    assert_eq!(resolved.saturation, 1.0);
    assert_eq!(blended, 0);
}

#[test]
fn a_volume_without_a_pose_is_skipped() {
    let mut registry = Registry::new();
    let e = registry.spawn((box_volume(10.0, 0, 0.0, 1.0, false), saturation(0.0)));
    assert!(registry.get::<GlobalTransform>(e).is_none());
    let (resolved, blended) = post_fx_at(&mut registry, [0.0; 3]);
    assert_eq!(resolved.saturation, 1.0);
    assert_eq!(blended, 0);
}

/// A block whose every field holds a value no other field has, none of them the neutral one, and
/// whose mask marks nothing. The fields come from the component itself, so one added later is
/// covered the day it is added.
fn filled() -> PostFxSettings {
    use luna_ecs::{Component, ScalarKind};
    let mut registry = Registry::new();
    let desc = PostFxSettings::descriptor();
    let mut fields = serde_json::Map::new();
    let mut n = 0u32;
    for field in &desc.fields {
        let mut scalars = vec![];
        for _ in 0..field.count {
            n += 1;
            scalars.push(match field.kind {
                ScalarKind::F32 => serde_json::json!(n as f32 * 0.25 + 100.0),
                _ => serde_json::json!(n + 100),
            });
        }
        let value = match field.count {
            1 => scalars.remove(0),
            _ => serde_json::Value::Array(scalars),
        };
        fields.insert(field.name.clone(), value);
    }
    let mut bytes = vec![0u8; desc.size as usize];
    luna_app::reflect::write(&mut registry, &desc, &fields.into(), &mut bytes).unwrap();
    let id = registry.register::<PostFxSettings>();
    let holder = registry.spawn((PostFxSettings::NEUTRAL,));
    registry.insert_raw(holder, &[(id, &bytes)]).unwrap();
    let mut all = *registry.get::<PostFxSettings>(holder).unwrap();
    all.overrides = 0;
    all
}

#[test]
fn every_field_reaches_the_gpu_block() {
    // One volume that marks everything, so a field left out of the fold is caught here rather
    // than in an image test.
    let mut registry = Registry::new();
    let mut all = filled();
    all.overrides = PostFxSettings::ALL;
    let neutral = PostFxSettings::NEUTRAL;
    assert!(
        all.reflection_temporal != neutral.reflection_temporal && all.tonemap != neutral.tonemap,
        "the block was filled: {all:?}"
    );
    volume(
        &mut registry,
        [0.0; 3],
        1.0,
        box_volume(10.0, 0, 0.0, 1.0, false),
        all,
    );
    let (resolved, _) = post_fx_at(&mut registry, [0.0; 3]);
    assert_eq!(resolved, all);
    // And every bit is distinct and inside ALL.
    let mut seen = 0;
    for bit in 0..PostFxSettings::FIELD_COUNT {
        let bit = 1u64 << bit;
        assert_eq!(seen & bit, 0);
        seen |= bit;
    }
    assert_eq!(seen, PostFxSettings::ALL);
}

#[test]
fn each_overrides_bit_blends_its_own_field_and_no_other() {
    // Bit n is the nth field after the mask. A volume that fills every field and marks one bit
    // changes that bit's field alone, so a fold that pairs a bit with a neighbour's field fails
    // here whatever the two fields are.
    use luna_ecs::Component;
    let all = filled();
    let (neutral, changed) = (PostFxSettings::default().to_json(), all.to_json());
    let desc = PostFxSettings::descriptor();
    let fields = desc.fields.iter().filter(|f| f.name != "overrides");
    for (bit, field) in fields.enumerate() {
        let mut registry = Registry::new();
        let marked = PostFxSettings {
            overrides: 1 << bit,
            ..all
        };
        volume(
            &mut registry,
            [0.0; 3],
            1.0,
            box_volume(10.0, 0, 0.0, 1.0, false),
            marked,
        );
        let resolved = post_fx_at(&mut registry, [0.0; 3]).0.to_json();
        for (name, value) in resolved.as_object().unwrap() {
            let expected = match *name == field.name {
                true => &changed[name],
                false => &neutral[name],
            };
            assert_eq!(
                value, expected,
                "bit {bit} is `{}`'s, and `{name}` is what it left",
                field.name
            );
        }
    }
}

#[test]
fn every_component_field_has_an_overrides_bit() {
    // The block's mask must be able to name every setting it holds: a field added without a bit
    // can never be blended from a volume, and that is invisible until someone tries.
    use luna_ecs::Component;
    let fields = PostFxSettings::descriptor().fields.len() as u32;
    assert_eq!(
        fields,
        PostFxSettings::FIELD_COUNT + 1,
        "every field but `overrides` has a bit"
    );
}

#[test]
fn the_target_exposure_puts_middle_grey_on_the_scene_luminance() {
    // A scene whose average luminance is middle grey needs no shift at all.
    assert!(target_exposure(0.18, -6.0, 8.0).abs() < 1e-4);
    // Twice as bright asks for one stop less, half as bright for one stop more.
    assert!((target_exposure(0.36, -10.0, 10.0) + 1.0).abs() < 1e-4);
    assert!((target_exposure(0.09, -10.0, 10.0) - 1.0).abs() < 1e-4);
    // And a black frame is not an infinite shift.
    assert_eq!(target_exposure(0.0, -6.0, 8.0), 8.0);
}

#[test]
fn the_target_exposure_stays_between_its_limits() {
    assert_eq!(target_exposure(1e-6, -2.0, 3.0), 3.0, "a dark scene clamps");
    assert_eq!(target_exposure(1e6, -2.0, 3.0), -2.0, "a bright one too");
    // Limits given the other way round still bound the answer.
    assert_eq!(target_exposure(1e-6, 3.0, -2.0), 3.0);
}

#[test]
fn adaptation_uses_the_speed_of_the_direction_it_travels() {
    // Two stops up, as a scene that got darker asks for: a tenth of a second at speed 10 covers
    // 1 - e^-1 of the way.
    let up = adapt_exposure(0.0, 2.0, 1.0, 10.0, 0.1);
    assert!((up - 2.0 * (1.0 - (-1.0f32).exp())).abs() < 1e-4, "{up}");
    // The other way uses the other speed: the same step at speed 1 covers far less.
    let down = adapt_exposure(2.0, 0.0, 1.0, 10.0, 0.1);
    assert!(
        (down - (2.0 - 2.0 * (1.0 - (-0.1f32).exp()))).abs() < 1e-4,
        "{down}"
    );
    // A settled scene does not move, and a zero step is a no-op.
    assert_eq!(adapt_exposure(1.5, 1.5, 3.0, 10.0, 0.1), 1.5);
    assert_eq!(adapt_exposure(1.5, 4.0, 3.0, 10.0, 0.0), 1.5);
}

#[test]
fn the_default_speeds_follow_a_brightening_scene_at_three_and_a_darkening_one_at_ten() {
    let s = PostFxSettings::NEUTRAL;
    // The scene got a stop brighter, so the exposure falls: a tenth of a second at speed 3.
    let fell = adapt_exposure(0.0, -1.0, s.adapt_to_bright, s.adapt_to_dark, 0.1);
    assert!((fell + (1.0 - (-0.3f32).exp())).abs() < 1e-4, "{fell}");
    // A stop darker, and it rises at speed 10.
    let rose = adapt_exposure(0.0, 1.0, s.adapt_to_bright, s.adapt_to_dark, 0.1);
    assert!((rose - (1.0 - (-1.0f32).exp())).abs() < 1e-4, "{rose}");
}

#[test]
fn the_stats_json_names_every_setting_the_block_holds() {
    // `render.stats` shows the block an agent cannot otherwise see; a field missing from it is a
    // setting nobody can read back.
    use luna_ecs::Component;
    let json = PostFxSettings::NEUTRAL.to_json();
    let mut keys: Vec<&str> = json
        .as_object()
        .unwrap()
        .keys()
        .map(|k| k.as_str())
        .collect();
    keys.sort_unstable();
    let mut fields: Vec<String> = PostFxSettings::descriptor()
        .fields
        .iter()
        .map(|f| f.name.clone())
        .filter(|name| name != "overrides")
        .collect();
    fields.sort_unstable();
    assert_eq!(
        keys,
        fields.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
        "the JSON matches the component"
    );
}
