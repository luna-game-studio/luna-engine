//! Post-process settings as a script writes them: a volume marks what it overrides by field name.

use luna::App;
use luna::luna_renderer::{Backend, RendererConfig, RendererModule, Target, post_fx_at};
use luna::luna_scene::SceneModule;
use luna::luna_script::{MODULE, ScriptHost, ScriptSettings};
use serde_json::json;

/// The renderer with no GPU, and a script host that runs `script.eval`.
fn app() -> App {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    let config = RendererConfig {
        backend: Backend::Null,
        target: Target::Offscreen {
            width: 16,
            height: 16,
        },
        ..RendererConfig::default()
    };
    app.add_module(RendererModule::new(config)).unwrap();
    app.add_module(ScriptHost).unwrap();
    let host = app.registry.find_singleton(MODULE).unwrap();
    app.registry.get_mut::<ScriptSettings>(host).unwrap().eval = 1;
    app
}

#[test]
fn a_script_marks_what_a_volume_overrides_by_field_name() {
    let mut app = app();
    // One group marked as it is spawned, another set afterwards. `fade` and `reflection_temporal`
    // were bits 36 and 56 of a mask a script could only write through 32-bit shifts.
    app.invoke(
        "script.eval",
        json!({ "code": r#"
            import { CameraArtifactsSettings, PostFxVolume, ReflectionSettings } from "luna.renderer";
            import { Transform } from "luna.scene";
            const room = luna.registry.spawn([
                [Transform, {}],
                [PostFxVolume, { bounded: false }],
                [ReflectionSettings, { override_reflection_temporal: true, reflection_temporal: 0.5 }],
                [CameraArtifactsSettings, {}],
            ]);
            luna.registry.set(room, CameraArtifactsSettings, { override_fade: true, fade: 0.75 });
        "# }),
    )
    .unwrap();
    app.update();
    let (resolved, blended) = post_fx_at(&mut app.registry, [0.0; 3]);
    assert_eq!(blended, 1);
    assert_eq!(resolved.reflections.reflection_temporal, 0.5);
    assert_eq!(resolved.artifacts.fade, 0.75);
    // What the volume holds but does not mark stays the project's.
    let defaults = luna::luna_renderer::post_fx_defaults(&app.registry);
    assert_eq!(
        resolved.reflections.reflection_distance,
        defaults.reflections.reflection_distance
    );
    assert_eq!(resolved.artifacts.vignette, defaults.artifacts.vignette);
}
