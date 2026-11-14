//! The post-process settings fold: volumes blended into one block per view, no GPU needed.

use glam::{Affine3A, Vec3};
use luna_ecs::{Component, ComponentDesc, Entity, Registry};
use luna_renderer::{
    AntialiasingSettings, CameraArtifactsSettings, ColorGradingSettings, ExposureSettings, PostFx,
    PostFxVolume, ToneMappingSettings, adapt_exposure, post_fx_at, target_exposure,
};
use luna_scene::GlobalTransform;
use serde_json::{Map, Value, json};

/// A volume entity at `at` (an unrotated, unscaled pose unless `scale` says otherwise) holding
/// the setting group `settings`.
fn volume(
    registry: &mut Registry,
    at: [f32; 3],
    scale: f32,
    volume: PostFxVolume,
    settings: impl Component,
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

/// A grading group that sets only saturation, to `value`.
fn saturation(value: f32) -> ColorGradingSettings {
    ColorGradingSettings {
        saturation: value,
        override_saturation: true,
        ..ColorGradingSettings::NEUTRAL
    }
}

/// Put the renderer's defaults on its singleton.
fn set_defaults(registry: &mut Registry, defaults: PostFx) {
    let singleton = registry.singleton("luna.renderer");
    defaults.insert(registry, singleton);
}

#[test]
fn a_registry_without_volumes_renders_with_the_defaults() {
    let mut registry = Registry::new();
    let mut defaults = PostFx::NEUTRAL;
    defaults.bloom.bloom_intensity = 2.0;
    defaults.grading.saturation = 0.75;
    set_defaults(&mut registry, defaults);
    let (resolved, blended) = post_fx_at(&mut registry, [0.0; 3]);
    assert_eq!(resolved, defaults);
    assert_eq!(blended, 0);
}

#[test]
fn a_registry_without_settings_renders_with_the_default_block() {
    let mut registry = Registry::new();
    let (resolved, _) = post_fx_at(&mut registry, [0.0; 3]);
    assert_eq!(resolved, PostFx::default());
}

#[test]
fn a_volume_changes_only_the_settings_it_marks() {
    let mut registry = Registry::new();
    let mut defaults = PostFx::NEUTRAL;
    defaults.bloom.bloom_intensity = 2.0;
    set_defaults(&mut registry, defaults);
    // Marks saturation only: the bloom default survives.
    volume(
        &mut registry,
        [0.0; 3],
        1.0,
        box_volume(10.0, 0, 0.0, 1.0, false),
        saturation(0.25),
    );
    let (resolved, blended) = post_fx_at(&mut registry, [0.0; 3]);
    assert_eq!(resolved.grading.saturation, 0.25);
    assert_eq!(
        resolved.grading.contrast, 1.0,
        "an unmarked setting keeps the default"
    );
    assert_eq!(
        resolved.bloom.bloom_intensity, 2.0,
        "and so does a group the volume lacks"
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
    assert_eq!(outside.0.grading.saturation, 1.0, "outside: the defaults");
    assert_eq!(outside.1, 0);
    let inside = post_fx_at(&mut registry, [0.5, 0.5, 0.5]);
    assert_eq!(inside.0.grading.saturation, 0.0, "inside: the volume");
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
    assert_eq!(
        post_fx_at(&mut registry, [0.0; 3]).0.grading.saturation,
        0.0
    );
    // Halfway through the radius: distance 2, weight 0.5, saturation halfway from 1 to 0.
    assert_eq!(
        post_fx_at(&mut registry, [3.0, 0.0, 0.0])
            .0
            .grading
            .saturation,
        0.5
    );
    // Past the radius: not collected.
    let far = post_fx_at(&mut registry, [5.0, 0.0, 0.0]);
    assert_eq!(far.0.grading.saturation, 1.0);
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
    assert_eq!(
        post_fx_at(&mut registry, [9.0, 0.0, 0.0])
            .0
            .grading
            .saturation,
        0.0
    );
    // Half a meter outside: half the weight.
    assert_eq!(
        post_fx_at(&mut registry, [10.5, 0.0, 0.0])
            .0
            .grading
            .saturation,
        0.5
    );
    // Two meters outside it is not reached at all.
    let outside = post_fx_at(&mut registry, [12.0, 0.0, 0.0]);
    assert_eq!(outside.0.grading.saturation, 1.0);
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
        post_fx_at(&mut registry, [5.0, 0.0, 0.0])
            .0
            .grading
            .saturation,
        0.25
    );
    // 5 units along y is 4 outside the box's short axis: not collected.
    assert_eq!(
        post_fx_at(&mut registry, [0.0, 5.0, 0.0])
            .0
            .grading
            .saturation,
        1.0
    );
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
        post_fx_at(&mut registry, [2.0, 0.0, 0.0])
            .0
            .grading
            .saturation,
        0.0,
        "inside"
    );
    let half_way = post_fx_at(&mut registry, [5.0, 0.0, 0.0])
        .0
        .grading
        .saturation;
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
    let along = post_fx_at(&mut registry, [6.0, 0.0, 0.0])
        .0
        .grading
        .saturation;
    assert!((along - 0.5).abs() < 1e-5, "2 m past the long end: {along}");
    let across = post_fx_at(&mut registry, [0.0, 3.0, 0.0])
        .0
        .grading
        .saturation;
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
        assert_eq!(resolved.grading.saturation, 1.0, "at {eye:?}");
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
    assert_eq!(
        post_fx_at(&mut registry, [0.0; 3]).0.grading.saturation,
        0.5
    );
    volume(
        &mut registry,
        [0.0; 3],
        1.0,
        box_volume(1.0, 0, 0.0, 0.0, true),
        saturation(0.0),
    );
    let (resolved, blended) = post_fx_at(&mut registry, [0.0; 3]);
    assert_eq!(
        resolved.grading.saturation, 0.5,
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
    assert_eq!(
        post_fx_at(&mut registry, [0.0; 3]).0.grading.saturation,
        0.5
    );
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
        post_fx_at(&mut registry, [0.0; 3]).0.grading.saturation,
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
    let first = post_fx_at(&mut registry, [0.0; 3]).0.grading.saturation;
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
    assert_eq!(post_fx_at(&mut other, [0.0; 3]).0.grading.saturation, 0.0);
}

#[test]
fn a_tone_mapping_mode_switches_at_half_weight() {
    let mut registry = Registry::new();
    assert_eq!(
        ToneMappingSettings::NEUTRAL.tonemap,
        0,
        "ACES is the default mode"
    );
    let settings = ToneMappingSettings {
        tonemap: 1,
        override_tonemap: true,
        ..ToneMappingSettings::NEUTRAL
    };
    volume(
        &mut registry,
        [0.0; 3],
        1.0,
        box_volume(1.0, 0, 0.0, 0.4, true),
        settings,
    );
    assert_eq!(
        post_fx_at(&mut registry, [0.0; 3]).0.tone_mapping.tonemap,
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
        post_fx_at(&mut registry, [0.0; 3]).0.tone_mapping.tonemap,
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
    let settings = ColorGradingSettings {
        grading_lut: Some(table),
        override_grading_lut: true,
        grading_lut_weight: 1.0,
        override_grading_lut_weight: true,
        ..ColorGradingSettings::NEUTRAL
    };
    assert_eq!(
        ColorGradingSettings::NEUTRAL.grading_lut,
        None,
        "no table by default"
    );
    assert_eq!(ColorGradingSettings::NEUTRAL.grading_lut_weight, 0.0);
    for weight in [0.25, 0.75] {
        let mut registry = Registry::new();
        volume(
            &mut registry,
            [0.0; 3],
            1.0,
            box_volume(1.0, 0, 0.0, weight, true),
            settings,
        );
        let resolved = post_fx_at(&mut registry, [0.0; 3]).0.grading;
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
    assert_eq!(
        post_fx_at(&mut registry, [0.0; 3]).0.grading.grading_lut,
        None
    );
}

#[test]
fn eye_adaptation_fades_in_with_a_volumes_weight() {
    // How much of the adapted exposure a view takes is an amount: a volume a quarter of the way
    // in brings a quarter of it, instead of nothing below half weight and all of it from there.
    let settings = ExposureSettings {
        auto_exposure: 1.0,
        override_auto_exposure: true,
        ..ExposureSettings::NEUTRAL
    };
    for weight in [0.25, 0.5, 0.75] {
        let mut registry = Registry::new();
        volume(
            &mut registry,
            [0.0; 3],
            1.0,
            box_volume(1.0, 0, 0.0, weight, true),
            settings,
        );
        let amount = post_fx_at(&mut registry, [0.0; 3]).0.exposure.auto_exposure;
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
    assert_eq!(
        post_fx_at(&mut registry, [0.0; 3]).0.grading.saturation,
        0.0
    );
    registry.despawn(e);
    let (resolved, blended) = post_fx_at(&mut registry, [0.0; 3]);
    assert_eq!(resolved.grading.saturation, 1.0);
    assert_eq!(blended, 0);
}

#[test]
fn a_volume_without_a_pose_is_skipped() {
    let mut registry = Registry::new();
    let e = registry.spawn((box_volume(10.0, 0, 0.0, 1.0, false), saturation(0.0)));
    assert!(registry.get::<GlobalTransform>(e).is_none());
    let (resolved, blended) = post_fx_at(&mut registry, [0.0; 3]);
    assert_eq!(resolved.grading.saturation, 1.0);
    assert_eq!(blended, 0);
}

#[test]
fn white_balance_lens_flare_and_sharpening_blend_from_a_volume() {
    let mut registry = Registry::new();
    let at = |registry: &mut Registry| post_fx_at(registry, [0.0; 3]).0;
    let before = at(&mut registry);
    let half = box_volume(10.0, 0, 0.0, 0.5, false);
    let white = ToneMappingSettings {
        white_temp: 8500.0,
        override_white_temp: true,
        white_tint: 0.5,
        override_white_tint: true,
        ..ToneMappingSettings::NEUTRAL
    };
    let flare = CameraArtifactsSettings {
        lens_flare: 1.0,
        override_lens_flare: true,
        ..CameraArtifactsSettings::NEUTRAL
    };
    let sharpen = AntialiasingSettings {
        sharpen: 1.0,
        override_sharpen: true,
        ..AntialiasingSettings::NEUTRAL
    };
    let e = volume(&mut registry, [0.0; 3], 1.0, half, white);
    registry.insert(e, (flare, sharpen));
    let resolved = at(&mut registry);
    assert_eq!(before.tone_mapping.white_temp, 6500.0);
    assert_eq!(resolved.tone_mapping.white_temp, 7500.0);
    assert_eq!(resolved.tone_mapping.white_tint, 0.25);
    assert_eq!(resolved.artifacts.lens_flare, 0.5);
    assert_eq!(resolved.antialiasing.sharpen, 0.5);
}

/// The settings `values` names, by name, whatever their group, written over zeros into the groups
/// on `entity`.
fn write_groups(registry: &mut Registry, entity: Entity, values: &Map<String, Value>) {
    for desc in PostFx::descriptors() {
        let id = registry.component_id_by_name(&desc.name).unwrap();
        let fields: Map<String, Value> = (values.iter())
            .filter(|(k, _)| desc.fields.iter().any(|f| f.name == **k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let mut bytes = vec![0u8; desc.size as usize];
        luna_app::reflect::write(registry, &desc, &fields.into(), &mut bytes).unwrap();
        registry.insert_raw(entity, &[(id, &bytes)]).unwrap();
    }
}

/// Every setting of every group at a value no other setting has, none of them the neutral one,
/// with the overrides `marked` says. The settings come from the components themselves, so one
/// added later is covered the day it is added.
fn filled(marked: impl Fn(&str) -> bool) -> Map<String, Value> {
    let mut values = Map::new();
    let mut n = 0u32;
    for desc in PostFx::descriptors() {
        for field in &desc.fields {
            n += 1;
            let value = match field.kind {
                luna_ecs::ScalarKind::Bool => json!(marked(&field.name)),
                luna_ecs::ScalarKind::F32 => json!(n as f32 * 0.25 + 100.0),
                _ => json!(n + 100),
            };
            values.insert(field.name.clone(), value);
        }
    }
    values
}

/// A registry with one unbounded volume holding every group, written from `values`, and the
/// volume.
fn volume_of(values: &Map<String, Value>) -> (Registry, Entity) {
    let mut registry = Registry::new();
    // Registers the groups.
    post_fx_at(&mut registry, [0.0; 3]);
    let e = registry.spawn((
        GlobalTransform::from_affine(Affine3A::IDENTITY),
        box_volume(10.0, 0, 0.0, 1.0, false),
    ));
    write_groups(&mut registry, e, values);
    (registry, e)
}

#[test]
fn every_setting_of_every_group_blends_from_a_volume() {
    // One volume that marks everything, so a setting left out of the fold is caught here rather
    // than in an image test.
    let all = filled(|_| true);
    let (mut registry, _) = volume_of(&all);
    let resolved = post_fx_at(&mut registry, [0.0; 3]).0.to_json();
    for (name, value) in resolved.as_object().unwrap() {
        assert_eq!(value, &all[name], "`{name}`");
    }
    let neutral = PostFx::NEUTRAL;
    assert_ne!(
        resolved["reflection_temporal"],
        json!(neutral.reflections.reflection_temporal)
    );
}

#[test]
fn each_override_blends_its_own_setting_and_no_other() {
    // A volume that fills every setting and marks one changes that setting alone, so a fold that
    // pairs an override with a neighbour's setting fails here whatever the two settings are.
    let neutral = PostFx::default().to_json();
    let changed = filled(|_| false);
    for name in neutral.as_object().unwrap().keys() {
        let mark = format!("override_{name}");
        let (mut registry, _) = volume_of(&filled(|f| f == mark));
        let resolved = post_fx_at(&mut registry, [0.0; 3]).0.to_json();
        for (other, value) in resolved.as_object().unwrap() {
            let expected = match other == name {
                true => &changed[other],
                false => &neutral[other],
            };
            assert_eq!(value, expected, "`{mark}` left `{other}` so");
        }
    }
}

#[test]
fn every_setting_has_an_override_and_every_override_a_setting() {
    // A setting added without its override could never be blended from a volume, and that is
    // invisible until someone tries.
    for desc in PostFx::descriptors() {
        let names: Vec<&str> = desc.fields.iter().map(|f| f.name.as_str()).collect();
        let (settings, marks) = names.split_at(names.len() / 2);
        let expected: Vec<String> = settings.iter().map(|s| format!("override_{s}")).collect();
        assert_eq!(marks, expected, "`{}`", desc.name);
        assert!(
            (desc.fields[settings.len()..].iter()).all(|f| f.kind == luna_ecs::ScalarKind::Bool),
            "`{}`",
            desc.name
        );
    }
}

/// `desc` with one more setting, and its override, ahead of the others.
fn with_a_setting_first(desc: &ComponentDesc) -> ComponentDesc {
    use luna_ecs::{FieldDesc, FieldHint, ScalarKind};
    let mut later = desc.clone();
    // The others move by a whole alignment, so a field that needed one still has it.
    let shift = desc.align.max(4);
    for f in &mut later.fields {
        f.offset += shift;
    }
    let field = |name: &str, offset, kind| FieldDesc {
        name: name.into(),
        offset,
        kind,
        count: 1,
        hint: FieldHint::None,
    };
    later.fields.insert(0, field("added", 0, ScalarKind::F32));
    later
        .fields
        .push(field("override_added", desc.size + shift, ScalarKind::Bool));
    later.size = (desc.size + shift + 1).next_multiple_of(desc.align);
    later.default = vec![];
    later
}

/// The fields of `entity`'s component `name` as JSON.
fn read(registry: &Registry, entity: Entity, desc: &ComponentDesc) -> Value {
    let id = registry.component_id_by_name(&desc.name).unwrap();
    let at = registry.get_raw(entity, id).unwrap();
    // SAFETY: the component's row is `desc.size` bytes, and nothing changes the Registry here.
    let bytes = unsafe { std::slice::from_raw_parts(at, desc.size as usize) };
    luna_app::reflect::read(registry, desc, bytes).unwrap()
}

#[test]
fn inserting_a_setting_into_a_group_changes_no_stored_volume() {
    // Saved by an engine whose groups are as they are now...
    let marked = ["override_reflection_temporal", "override_fade"];
    let mut values = filled(|f| marked.contains(&f));
    // A saved entity field holds an entity or none.
    values.insert("grading_lut".into(), json!(0));
    let (registry, e) = volume_of(&values);
    let saved = registry.snapshot(false);
    // ...and loaded by one that has one more setting at the front of every group.
    let mut later = Registry::new();
    for desc in PostFx::descriptors() {
        later.register_dynamic(with_a_setting_first(&desc)).unwrap();
    }
    later.restore(&saved).unwrap();
    for desc in PostFx::descriptors() {
        let before = read(&registry, e, &desc);
        let after = read(&later, e, &with_a_setting_first(&desc));
        for (name, value) in before.as_object().unwrap() {
            assert_eq!(&after[name], value, "`{name}` of `{}`", desc.name);
        }
        assert_eq!(after["override_added"], json!(false));
    }
}

#[test]
fn a_scene_file_marks_what_a_volume_overrides_by_field_name() {
    let mut app = luna_app::App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    post_fx_at(&mut app.registry, [0.0; 3]);
    let scene = json!({ "scene": {}, "entity": [{
        "name": "room",
        "PostFxVolume": { "bounded": false },
        "ReflectionSettings": { "reflection_temporal": 0.5, "override_reflection_temporal": true },
        "Transform": {},
    }] });
    let root = app.invoke("scene.load", json!({ "scene": scene })).unwrap();
    app.update();
    let (resolved, blended) = post_fx_at(&mut app.registry, [0.0; 3]);
    assert_eq!(blended, 1);
    assert_eq!(resolved.reflections.reflection_temporal, 0.5);
    let saved = app
        .invoke("scene.save", json!({ "root": root["root"] }))
        .unwrap();
    assert_eq!(
        saved["entity"][0]["ReflectionSettings"]["override_reflection_temporal"],
        json!(true),
        "{saved}"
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
    let s = ExposureSettings::NEUTRAL;
    // The scene got a stop brighter, so the exposure falls: a tenth of a second at speed 3.
    let fell = adapt_exposure(0.0, -1.0, s.adapt_to_bright, s.adapt_to_dark, 0.1);
    assert!((fell + (1.0 - (-0.3f32).exp())).abs() < 1e-4, "{fell}");
    // A stop darker, and it rises at speed 10.
    let rose = adapt_exposure(0.0, 1.0, s.adapt_to_bright, s.adapt_to_dark, 0.1);
    assert!((rose - (1.0 - (-1.0f32).exp())).abs() < 1e-4, "{rose}");
}

#[test]
fn the_stats_json_names_every_setting_of_every_group() {
    // `render.stats` shows the settings an agent cannot otherwise see; one missing from it is a
    // setting nobody can read back.
    let json = PostFx::NEUTRAL.to_json();
    let mut keys: Vec<&str> = json
        .as_object()
        .unwrap()
        .keys()
        .map(|k| k.as_str())
        .collect();
    keys.sort_unstable();
    let mut settings: Vec<String> = (PostFx::descriptors().iter())
        .flat_map(|d| d.fields.iter().map(|f| f.name.clone()))
        .filter(|name| !name.starts_with("override_"))
        .collect();
    settings.sort_unstable();
    assert_eq!(keys, settings, "the JSON matches the components");
}
