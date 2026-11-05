# Module authoring guide

How to add functionality to luna-engine so that it can be enabled, disabled and hot-plugged without disturbing the rest of the engine, and so that agents can use it. The rules behind this guide are in [design/modules.md](../design/modules.md).

## The paradigm in five rules

1. **Data is POD components.** Declare them with `luna_ecs::component!`, or register a JSON layout descriptor through the ABI. No pointers, `String`, `Vec`, `Box` or references inside a component. Variable-size data belongs in resources or assets owned by the engine.
2. **State lives in the World.** A module keeps nothing it cannot rebuild in `load`. This is what makes unload and reload free: the data stays, the code comes and goes.
3. **Behavior is systems over queries.** A system runs with exclusive access to the World. Parallelism comes from `par_for_each*`, which splits rows into ranges on worker threads. Structural changes go through `Commands`.
4. **Modules talk only through the World and capabilities.** No function pointers or shared memory between modules.
5. **Every feature ships capabilities.** Each module registers at least one capability with a summary, an input schema and runnable examples. `luna_app::testing::check_capabilities` enforces this in tests.

## A static module (Rust)

```rust
use luna::{component, App, CapabilityDesc, Effects, Example, Module, ModuleContext, ModuleError, ModuleManifest, Stage};
use serde_json::json;

component! { pub struct Spin { pub speed: f32 } }

pub struct SpinModule;

impl Module for SpinModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.spin", "0.1.0", &["luna.renderer"])
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.world().register::<Spin>();
        ctx.add_system(Stage::Update, "spin", |world| {
            let mut q = world.query::<(&mut luna::luna_renderer::Transform, &Spin)>();
            q.par_for_each(world, |(t, s)| { /* rotate t by s.speed */ });
        });
        ctx.capability(
            CapabilityDesc {
                summary: "Sets the spin speed of every spinning entity.".into(),
                input_schema: json!({"type": "object", "properties": {"speed": {"type": "number"}}, "required": ["speed"]}),
                examples: vec![Example::new(json!({"speed": 2.0}), "spin faster")],
                ..CapabilityDesc::new("spin.set_speed", Effects::Mutating)
            },
            |app, args| { /* … */ Ok(json!({})) },
        )?;
        Ok(())
    }
}
```

`app.disable_module("game.spin")` removes the system and the capability. The `Spin` components stay in the World, and `enable_module` brings the behavior back.

## A hot module (native library or wasm)

A hot module depends only on `luna-abi`. It builds as a `cdylib` for native use and for `wasm32-unknown-unknown`, and implements `luna_abi::HotModule`; the `luna_module!` macro generates the exports. See `crates/luna-example-hot-counter` for a complete module: a component, a parallel system and two capabilities.

- Load: `app.load_hot_module("path/to/counter.wasm")` or the `module.load_hot` capability.
- Reload after rebuilding: `app.reload_module("counter")` or `module.reload`. Components re-bind by name and their values persist.
- A panic or trap marks the module `Faulted` and unloads it; the engine keeps running.

## From C (and future script hosts)

`crates/luna-capi/include/luna.h`: open a module with `luna_module_begin`, then register components (JSON descriptors), systems (chunk callbacks) and capabilities (callbacks), and close it with `luna_module_end`. Disabling the module removes everything it registered.

## Testing a module

- Test behavior through the App: spawn entities, call `app.update()`, read components.
- Call `check_capabilities(|| make_app(), "game.spin")` so every capability example runs against a fresh App.
- Rendering features: render offscreen with `RendererConfig { target: Offscreen { .. } }` and read pixels or `render.stats`.
