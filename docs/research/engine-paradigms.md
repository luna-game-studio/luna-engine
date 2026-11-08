# Research: engine-level architecture paradigms across major engines

Question (issue #116, map #115): how do major engines structure the engine itself, which constraints do they impose on engine-level, gameplay and extension code, and what do those choices cost and buy? Dimensions: object model, ownership and lifetime, reflection and serialization, code organization, concurrency, data (world and assets), subsystem boundaries, change tracking, determinism and hot reload.

Requirements served: R11.0 (survey), R11.1 (the paradigm is designed from luna's goals), R11.3 (where physics data lives). The evidence feeds the paradigm design and the engine-wide refactor; it does not decide them.

Notes: researched 2026-11-08. Each claim cites its source. "Derived:" marks a conclusion drawn from cited facts rather than stated by a source. Earlier notes already cover archetype storage internals ([ecs-archetype.md](ecs-archetype.md)) and dynamic library and wasm loading ([hot-plug-modules.md](hot-plug-modules.md)); this note cites them instead of repeating them. Companion notes for the same map: [gameplay-paradigms.md](gameplay-paradigms.md) covers the gameplay layer, [extension-paradigms.md](extension-paradigms.md) covers plugins, ABI versioning and extension points, and [luna-architecture-audit.md](luna-architecture-audit.md) covers luna's current rules and their gaps.

## Sources

Source code was read at these versions (shallow clones under `/tmp/claude-1000/refs/`, Godot at `/tmp/claude-1000/godot-src`). A citation like `GD core/object/object.h:874` means that file at that line in the tree below.

| Key | Engine | Version | Tree |
|---|---|---|---|
| `GD` | Godot | 4.7.2-stable (ed1daf0) | https://github.com/godotengine/godot/tree/4.7.2-stable |
| `BV` | Bevy | v0.20.1 (2026-10-28) | https://github.com/bevyengine/bevy/tree/v0.20.1 |
| `FL` | Flecs | v4.2.0 (2026-11-03) | https://github.com/SanderMertens/flecs/tree/v4.2.0 |
| `O3` | O3DE | 2605.0 | https://github.com/o3de/o3de/tree/2605.0 |
| `ST` | Stride | releases/4.4.1 | https://github.com/stride3d/stride/tree/releases/4.4.1 |
| `FY` | Fyrox | v1.0.0 | https://github.com/FyroxEngine/Fyrox/tree/v1.0.0 |
| `DF` | Defold engine | 1.14.0 | https://github.com/defold/defold/tree/1.14.0 |
| `DD` | Defold manuals | master cefbfd8 (2026-11-05) | https://github.com/defold/doc |

Engines without public source:

- **Unreal Engine 5**: official documentation on dev.epicgames.com, cited by URL.
- **Unity** (GameObject and Entities 1.3): docs.unity3d.com and docs.unity.com, cited by URL.
- **The Machinery** (Our Machinery, discontinued 2022): the company blog, read from the Wayback Machine. `TM <slug>` means `https://ourmachinery.com/post/<slug>/` as archived by web.archive.org. Each post's date and author is given at first use.

Talks: GDC Vault session pages (official abstracts), the DICE-uploaded FrameGraph slides on SlideShare, and Mike Acton's slides in the CppCon 2014 repository. Where only an abstract was readable, the note says so.

## Summary of findings

- **Two object models, one convergent pattern.** Unreal, Unity GameObject, Godot, O3DE, Stride, Fyrox and Defold use objects with components or inheritance. Unity Entities, Unreal Mass, Bevy, Flecs and The Machinery use archetype ECS. Even the object engines keep hot data out of the objects. Each subsystem keeps its own store keyed by handles: Godot servers and RIDs, Unreal scene proxies, O3DE feature processors, Stride render objects, Defold "component worlds". The object is a front end that pushes changes into that store.
- **Cross-boundary references are ids, not pointers.** Godot's servers hand out generation-checked RIDs (`GD core/templates/rid_owner.h:157-235`). Unreal forbids the render thread from touching `UPrimitiveComponent` memory and the game thread from touching a registered `FPrimitiveSceneProxy`. Fyrox's `Handle<T>` carries a generation (`FY fyrox-core/src/pool/handle.rs:42-47`). Pointers survive only inside one owner.
- **Reflection exists to feed serialization, editors, scripting, networking and reload.** It is generated (Unreal UHT, Stride's assembly processor), registered by macro (Godot ClassDB, O3DE's Serialize/Edit/Behavior contexts), derived (Bevy `Reflect`, Fyrox `Reflect` + `Visit`) or plain runtime data (Flecs meta, where components are entities; Defold protobuf DDF). Only the data-schema kind crosses a C ABI unchanged.
- **Module units always declare dependencies, but few can be removed at runtime.** Bevy's `Plugin` has build, ready, finish and cleanup, and no removal. O3DE's module manager loads gems and unloads them all at shutdown; it has no per-gem reload call. Godot reloads GDExtensions only in the editor. Unreal patches code with Live Coding. The Machinery loads the new DLL before unloading the old one. Only Flecs states a rule that keeps modules swappable: order at module granularity, never between individual systems (`FL docs/DesignWithFlecs.md:182`).
- **Concurrency comes in three families.** The first is a main thread plus subsystem threads fed by command queues (Godot servers, Unreal game/render/RHI threads). The second is job graphs, often on fibers (Naughty Dog, Destiny, The Machinery, `UE::Tasks`, O3DE TaskGraph). The third is ECS schedulers that run on declared access (Bevy's multi-threaded executor, Flecs worker slices, Unity jobs with a safety system, Mass processors). Every family needs four rules: declare reads and writes, defer structural changes to sync points, keep thread-affine APIs off workers, and order work by phases.
- **Deferred structural change is universal in ECS engines.** Flecs stages commands while the world is read-only (`FL docs/Systems.md:1084-1110`). Unity requires structural changes on the main thread and calls them "the primary cause of sync points". Mass batches its command buffer. Bevy inserts `ApplyDeferred` automatically (`BV crates/bevy_ecs/src/schedule/schedule.rs:1852-1861`).
- **Authoring data and runtime data are separate formats, joined by an offline or background build step.** Examples: Unity baking, O3DE's Asset Processor and spawnables, Bevy's asset processor, Defold's bob, Stride's asset compiler, Unreal cooking. Templates with per-property overrides are everywhere: Unreal CDOs, Unity prefabs, Fyrox `InheritableVariable`, The Machinery's prototype override bitmask, Bevy BSN.
- **Subsystem sync is pull-based and batched at a frame point.** Unreal marks render state dirty and sends it "at the end of the frame". Godot queues server calls. Bevy runs sync then extract into a render sub-world. Stride extracts copies, then prepares. The Machinery's analysis of syncing an ECS with a stateful physics engine settles on brute force, or polled per-component change lists. It rejects callbacks because they break the scheduler's read/write reasoning (`TM syncing-a-data-oriented-ecs`, 2019).
- **Change tracking granularity ranges from row to table.** Bevy keeps per-row ticks. Unity keeps per-chunk versions, which writers bump just by asking for write access. Flecs keeps per-table counters and lists the changes it cannot see. Godot uses dirty flags and notification lists flushed several times a frame. Unreal uses dirty flags sent at end of frame. O3DE uses EBus notifications.
- **Determinism is a property of specific subsystems, not of any engine core.** Unity Physics claims to be "completely deterministic" and is stateless by design. Jolt and Stride's Bepu offer it as an option. Chaos offers resimulation. Overwatch's netcode "leverages determinism". In cores, Bevy's schedule build is deterministic but its multi-threaded executor is not. Flecs orders systems by entity id but leaves observer order undefined. Defold and Godot leave component and script update order unspecified.
- **Code hot reload splits two ways.** One way is serialize and rebuild: Unity domain reload, Stride's YAML round trip, Fyrox `Visit`, Godot GDExtension storing storage properties. The other is patch in place: Unreal Live Coding, Bevy hotpatching via subsecond, The Machinery's `memcpy` of a plugin state struct. All of them forbid or warn against layout changes, static state and leaked pointers into unloaded code.

---

## 1. Object model

| Engine | Unit of identity | Behavior lives in | Composition | Hot data lives in |
|---|---|---|---|---|
| Unreal 5 | `UObject` / `AActor` + `UActorComponent` | virtual methods, tick functions, subsystems | inheritance + components | proxies on the render thread (§7); Mass fragments for crowds |
| Unreal Mass | entity (archetype ECS) | stateless processors | fragments, tags, chunk fragments, traits | archetype chunks |
| Unity GameObject | `GameObject` + `Component` (`MonoBehaviour`) | per-script event functions | components | native engine objects behind managed wrappers |
| Unity Entities | `Entity` (index + version) | systems (`ISystem`, `SystemBase`) | unmanaged components, buffers, shared components | chunks |
| Godot 4 | `Object` → `Node` in a `SceneTree`; `RefCounted` / `Resource` | virtual `_notification`, scripts, signals | inheritance + child nodes | servers behind RIDs (§7) |
| Bevy | `Entity` | systems | components, required components, relationships | archetype tables |
| Flecs | entity (components, systems, phases and modules are entities too) | systems, observers | components, pairs, `IsA` prefabs, `ChildOf` | archetype tables |
| O3DE | `AZ::Entity` + `AZ::Component` | `Activate`/`Deactivate`, EBus handlers, system components | components with declared services | feature processors (render), AzPhysics scenes |
| Stride | `Entity` + `EntityComponent` | `EntityProcessor`s, scripts | components | processor data and render objects |
| Fyrox | `Node` in a `Graph` (pool) | `ScriptTrait`, `Plugin` | node types + scripts | the scene graph itself |
| Defold | game object + components in collections | Lua scripts (`on_message`), component types in C++ | components by type | per-type "component worlds" |
| The Machinery | ECS entity; The Truth objects for editor data | systems and engines; C API structs | components, prototypes | ECS + subsystem-owned stores |

Evidence:

- **Unreal Mass.** "Fragments and Entities are data-only elements which do not contain any logic." "Processors are stateless classes that supply the processing logic for Fragments." Entity Templates come from `MassEntityConfig` assets, and a Trait is "a collective name for Fragments and Processors supplying a given functionality" (https://dev.epicgames.com/documentation/en-us/unreal-engine/overview-of-mass-entity-in-unreal-engine). Processors have an execution order with `ExecuteInGroup`, `ExecuteBefore` and `ExecuteAfter` (https://dev.epicgames.com/documentation/unreal-engine/API/Runtime/MassEntity/FMassProcessorExecutionOrder), and can require the game thread (https://dev.epicgames.com/documentation/unreal-engine/API/Plugins/MassEntity/UMassProcessor/DoesRequireGameThreadExecution).
- **Unreal subsystems.** "Automatically instanced classes with managed lifetimes", created by Engine, Editor, GameInstance or LocalPlayer. They "help you avoid overriding engine classes" and are reached by `GetSubsystem<T>()` (https://dev.epicgames.com/documentation/en-us/unreal-engine/programming-subsystems-in-unreal-engine). Mass's own subsystems "are World subsystems" (Mass overview, above).
- **Unity Entities components** may hold blittable types, `bool`, `char`, `BlobAssetReference<T>`, `FixedString`, `FixedList`, fixed arrays and structs following the same rules (https://docs.unity3d.com/Packages/com.unity.entities@1.3/manual/components-unmanaged.html).
- **Godot.** `Object` dispatches notifications through generated `_notification_forwardv`/`_notification_backwardv` (`GD core/object/object.h:231-237`, `:536-537`). Classes register with `GDCLASS` (`GD core/object/object.h:248`).
- **O3DE components** implement `Activate()`/`Deactivate()` (`O3 Code/Framework/AzCore/AzCore/Component/Component.h:173-196`). Descriptors declare provided, dependent, required and incompatible services, which order activation (`:581-612`).
- **Stride.** An `EntityProcessor` is "triggered on various EntityManager events such as Entity and Component additions and removals" (`ST sources/engine/Stride.Engine/Engine/EntityProcessor.cs:17`). It builds per-entity data with `GenerateComponentData` and gets `OnEntityComponentAdding`/`Removed` (`:313-337`). Components name their processors with attributes: `ModelComponent` → `ModelTransformProcessor` + `ModelRenderProcessor` (`ST sources/engine/Stride.Engine/Engine/ModelComponent.cs:24-25`). Scripts are `SyncScript.Update()` or `AsyncScript.Execute()` returning a `Task` (`ST .../SyncScript.cs:12-20`, `.../AsyncScript.cs:14-31`).
- **Fyrox** "does not use ECS, instead it uses generational arenas (pools)… handle is just a pair of numbers, it won't cause issues with borrow checker" (`FY ARCHITECTURE.md:20-27`). Scripts implement `ScriptTrait` with `on_init`, `on_start`, `on_update`, `on_message`, `on_deinit` (`FY fyrox-impl/src/script/mod.rs:612-703`).
- **Defold** engine code registers component types with up to 25 hooks: new/delete world, create/destroy, init/final, update/fixed/late/post-update, render, on_message, on_input, on_reload, properties. The type also sets a `Prio` that "Defines the update order of the component types" (`DF engine/gameobject/src/dmsdk/gameobject/component.h:549-731`, macro `DM_DECLARE_COMPONENT_TYPE` at `:814-822`). Gameplay "does not do object orientation… object state is kept internally in script components… decoupled with asynchronous message passing" (`DD docs/en/manuals/message-passing.md`, intro).
- **The Machinery's Truth** is "a centralized system that stores the application data. It is based around IDs, objects, types and properties… sub-objects…, references…, prototypes… and change notifications" (`TM multi-threading-the-truth`, Niklas Gray, 2017-10-16).

Costs and buys:

- Object models buy local reasoning and an easy editor mapping (one node, one inspector). They cost pointer-chasing, virtual dispatch, and per-object update order that is "unspecified" in Defold (`DD docs/en/manuals/application-lifecycle.md:123`) and only adjustable per script class in Unity (`[DefaultExecutionOrder]`, https://docs.unity.com/en-us/engine/current/manual/unity-editor/editor-settings-reference/comp-manager-group/class-mono-manager).
- Archetype ECS buys bulk processing and declared access. It costs structural-change sync points and a harder mental model, which Flecs calls "one of the hardest things to do when not coming from an ECS background" (`FL docs/DesignWithFlecs.md:93-95`).
- Derived: every object engine above grew a second, data-oriented layer for its hot paths (servers, proxies, feature processors, processors, component worlds). The object layer stayed for authoring and scripting.

## 2. Ownership and lifetime

| Engine | Objects | Cross-system references | Assets |
|---|---|---|---|
| Unreal | GC by reachability; `UPROPERTY` references keep objects alive and are nulled on destroy | render thread uses proxies; must not dereference `UObject` | `UObject` assets, soft references |
| Unity GameObject | native object + managed wrapper; `Destroy` | instance references | `UnityEngine.Object` references |
| Unity Entities | index + version | `Entity` values | blob assets, entity scenes |
| Godot | `ObjectID` (slot + 39-bit validator); `RefCounted` / `Ref<T>`; `queue_free` | RIDs (32-bit validator per slot) | `Resource` (refcounted), UIDs |
| Bevy | generational `Entity`; despawn | `Entity`, relationships | `Handle<A>`: `Strong(Arc)` or `Uuid` |
| Flecs | generational entity; cleanup traits (`OnDelete`, `OnDeleteTarget`) | entities, pairs | — |
| O3DE | `EntityId`; `Activate`/`Deactivate` | EBus addresses, `Interface<T>` | `Asset<T>` refcounted, `AssetId` |
| Fyrox | `Pool<T>` + generational `Handle<T>` | handles | `Resource<T>` (Arc) |
| Defold | instance handles, URLs | messages to URLs | resource refcounting |
| The Machinery | Truth ids, handles | API registry pointers | Truth objects |

Evidence:

- **Unreal GC.** "The engine builds a reference graph to determine which UObjects are still in use." You "typically need to maintain a UPROPERTY reference to any Object you wish to keep alive". A raw pointer "will not be automatically nulled, nor will it prevent garbage collection". When an actor or component is destroyed, "all references to it that are visible to the reflection system" are nulled. Actors are "explicitly marked for destruction by calling their Destroy function" (https://dev.epicgames.com/documentation/en-us/unreal-engine/unreal-object-handling-in-unreal-engine).
- **Godot ObjectDB.** A slot is 128 bits: a 39-bit validator, a 24-bit free-list index and a refcounted flag (`GD core/object/object.h:874-887`). `RID_Alloc` stamps a random validator and marks slots uninitialized until set up. `get_or_null` checks the validator (`GD core/templates/rid_owner.h:92-235`). `RefCounted` holds a `SafeRefCount` (`GD core/object/ref_counted.h:36-59`). Deletions queue to the end of the frame (`GD scene/main/scene_tree.cpp:1626-1638`).
- **Bevy assets.** `Handle::Strong(Arc<StrongHandle>)` or `Handle::Uuid` (`BV crates/bevy_asset/src/handle.rs:115-121`). The crate docs warn that assets disappear when "you were probably too aggressive with the use of weak handles… you must ensure that at least one strong handle is held" (`BV crates/bevy_asset/src/lib.rs:100-103`).
- **Flecs cleanup traits** decide what happens to references when a component or a relationship target is deleted (`FL docs/ComponentTraits.md:280-311`).
- **O3DE `Interface<T>`** hands out raw pointers to registered singletons "across module boundaries… the assumption is that the registered system will outlive cached references" (`O3 Code/Framework/AzCore/AzCore/Interface/Interface.h:26-33`). Spawned entities are tied to a ticket: "all entities spawned using a ticket will be despawned when it's deleted" (`O3 Code/Framework/AzFramework/AzFramework/Spawnable/SpawnableEntitiesInterface.h:164-168`).
- **Unity NativeContainers** use allocators with lifetimes. Temp lasts "one frame or fewer". TempJob must be disposed "within four frames, or the console prints a warning". Persistent is "the slowest allocation" (https://docs.unity.com/en-us/engine/current/manual/scripting/programming-distribute-work-threads/job-system/thread-safe-types/native-container).

Costs and buys:

- GC buys safety for arbitrary object graphs in gameplay code. It costs collection pauses (Unreal exposes "Time Between Purging Pending Kill Objects"), pointer-shaped data that cannot cross a C ABI or wasm memory, and liveness that depends on reflection metadata.
- Generational ids buy stale-reference detection, relocation and serialization (ids are plain numbers). They cost a lookup per access and explicit despawn.
- Refcounted asset handles are the one place every engine accepts shared ownership. Derived: assets are immutable or copy-on-write in all of them, so sharing does not cause data races.

## 3. Reflection and serialization

| Engine | Mechanism | What it feeds |
|---|---|---|
| Unreal | `UCLASS`/`USTRUCT`/`UPROPERTY`/`UFUNCTION` macros, generated by UHT | GC, serialization, editor, Blueprint, replication, config |
| Unity GameObject | C# fields: `public` or `[SerializeField]`, `[Serializable]`, `[SerializeReference]` | YAML scenes and prefabs, inspector, domain reload |
| Unity Entities | type manager over unmanaged structs; baking | entity scenes (binary) |
| Godot | `ClassDB` binds methods and properties (`ADD_PROPERTY`), `PropertyInfo`, `Variant` | `.tscn`/`.tres`, scripting, editor, GDExtension, reload |
| Bevy | `#[derive(Reflect)]`, `TypeRegistry` | `DynamicWorld` (de)serialization, BSN scenes, `bevy_remote` |
| Flecs | meta addon: components are entities with members; JSON; Flecs Script | REST/explorer, scripts, serialization |
| O3DE | `SerializeContext`, `EditContext`, `BehaviorContext`, filled from each component's `Reflect()` | assets/prefabs, editor, Lua/ScriptCanvas |
| Stride | `[DataContract]` + generated serializers (assembly processor), YAML assets | assets, binary content, script reload |
| Fyrox | `Reflect` derive + `Visit` (visitor serializer) | scenes, editor, plugin reload |
| Defold | protobuf `.proto` "DDF" compiled to C++/Java | compiled resources (`.goc`, `.collectionc`) |
| The Machinery | Truth types and properties | editor, undo, collaboration, assets |

Evidence:

- **Unreal.** The macros "make UE aware of new classes, functions, and variables", are garbage collected, and are editable and Blueprint-exposed (https://dev.epicgames.com/documentation/en-us/unreal-engine/reflection-system-in-unreal-engine). "All UProperty values are automatically written or read unless explicitly marked" otherwise, and UProperties "can be tagged… to replicate" (object handling page, §2).
- **Unity serialization** takes a field that "Is `public`, or has a `[SerializeField]` attribute; is not `static`, `const`, `readonly`". Without `[SerializeReference]`, a derived instance in a base-typed field is serialized as the base class. Indirect cycles stop "after 10 levels" (https://docs.unity.com/en-us/engine/current/manual/programming-environment/code-reload-serialization/script-serialization/rules).
- **Godot.** `ADD_PROPERTY` binds setter and getter names on `ClassDB` (`GD core/object/object.h:47`, `GD core/object/class_db.h:97`). `PROPERTY_USAGE_STORAGE` decides what is saved and what a reload preserves (§10).
- **O3DE components** expose `Reflect(ReflectContext*)` (`O3 Code/Framework/AzCore/AzCore/Component/Component.h:573`). `BehaviorContext` supports on-demand reflection (`O3 Code/Framework/AzCore/AzCore/RTTI/ReflectContext.h:82`).
- **Stride** defines `DataContractAttribute` (`ST sources/core/Stride.Core/DataContractAttribute.cs:10`); serializers come from `Stride.Core.AssemblyProcessor` (`ST sources/core/`).
- **Fyrox** "Everything in the engine serialized by this serializer (visitor)" (`FY ARCHITECTURE.md:149-153`). `Plugin` requires `Visit + Reflect` (`FY fyrox-impl/src/plugin/mod.rs:574`).
- **Defold.** Game objects and collections are protobuf messages `PrototypeDesc` and `CollectionDesc` (`DF engine/gameobject/proto/gameobject/gameobject_ddf.proto:69`, `:130`), compiled by `ddfc` (`DF engine/ddf/src/ddfc.py`).
- **Flecs** meta and JSON are addons (`FL src/addons/meta`, `src/addons/json`). The remote API serves world data to tools (`FL docs/FlecsRemoteApi.md`).

Costs and buys:

- Code-generated class reflection (Unreal, Stride) buys rich metadata, but only for one language and through a special build step.
- Registration macros (Godot, O3DE) need no tool but repeat names by hand. O3DE splits serialize, edit and script metadata into three contexts so each consumer gets only what it needs.
- Data-schema reflection (Flecs meta, Defold DDF, Unity's blittable rule) describes layout, not behavior. Derived: it is the only kind that a C caller, a wasm module or a remote tool can read without the engine's language runtime.

## 4. Code organization: modules, plugins and dependency rules

| Engine | Unit | Dependencies declared in | Load / unload | Cross-unit calls |
|---|---|---|---|---|
| Unreal | module (`.Build.cs`), plugin (`.uplugin`) | `Public/PrivateDependencyModuleNames` | `LoadingPhase`; `StartupModule`/`ShutdownModule`; Live Coding patches | public headers, subsystems |
| Unity | assembly (`.asmdef`), package | asmdef references | domain reload | C# references |
| Godot | `modules/` (static), GDExtension (dynamic) | SCons `config.py` | init levels CORE → SERVERS → SCENE → EDITOR; extension reload in editor only | singletons, ClassDB, servers |
| Bevy | `Plugin`, `PluginGroup`, `SubApp`; crates | Cargo | `build` → `ready` → `finish` → `cleanup`; no removal | resources, events, systems |
| Flecs | module (import function), addons | import order | import is idempotent | components and phases |
| O3DE | Gem (`AZ::Module` + system components) | CMake + gem.json; component services | modules loaded at startup; `UnloadModules` unloads all | EBus, `Interface<T>` |
| Stride | assemblies, packages | csproj | editor assembly reload | C# references, processors |
| Fyrox | `Plugin` (static or Rust dylib) | Cargo | dylib plugins reload | `PluginContext` |
| Defold | native extension (`DM_DECLARE_EXTENSION`) | `ext.manifest` | static, built by the build server | Lua bindings, component types |
| The Machinery | plugin DLL with `load_xxx(reg, reload)` / `unload_xxx` | API registry lookups | load new, then unload old | C API structs in a registry |

Evidence:

- **Unreal.** Every module needs `[ModuleName].Build.cs`. Use `PublicDependencyModuleNames` "if you use the classes from a module publicly"; "private dependencies are preferred wherever possible". Headers under `Private` are "not exposed to any modules outside its owning module". Module types include `Runtime` and `Editor`. `IModuleInterface` gets load and unload calls (https://dev.epicgames.com/documentation/en-us/unreal-engine/unreal-engine-modules).
- **Godot.** Module init levels map one-to-one onto GDExtension levels (`GD modules/register_module_types.h:35-40`). The intended layering (core < servers < scene < editor) is convention only: the include checker only normalizes paths (`GD misc/scripts/validate_includes.py:52-90`), and `servers/` includes `scene/` headers (`GD servers/audio/audio_stream.h:37`, `GD servers/navigation_2d/navigation_server_2d.h:34-35`).
- **Bevy.** `Plugin::build`, `ready`, `finish`, `cleanup`, `name`, `is_unique` (`BV crates/bevy_app/src/plugin.rs:58-91`). No `remove_plugin` or `disable_plugin` exists in `crates/bevy_app/src` (searched). Dynamic plugins were removed in 0.15 ([hot-plug-modules.md §4.2](hot-plug-modules.md)).
- **Flecs.** "Importing a module twice has no penalties" (`FL docs/DesignWithFlecs.md:178`). "The granularity of control is at the module level, _never_ at the individual system level… modules may reimplement their features with different systems" (`:182`). Split modules into `components.*` and `systems.*` "so you can simply swap one physics implementation with another without changing application code" (`:185`). Systems that never matched an entity "remain dormant" (`:190`).
- **O3DE.** `AZ::Module` "enables static and dynamic modules… to connect with the running ComponentApplication" and registers descriptors and `GetRequiredSystemComponents` (`O3 Code/Framework/AzCore/AzCore/Module/Module.h:24-31`, `:71`). `ModuleManagerRequests` offers `LoadDynamicModule(s)`, `LoadStaticModules` and `IsModuleLoaded`, but no single-module unload (`O3 Code/Framework/AzCore/AzCore/Module/ModuleManagerBus.h:87-132`); `ModuleManager::UnloadModules` destroys and unloads all of them (`O3 .../ModuleManager.h:117-118`). The shared `AZ::Environment` warns that a variable with virtual functions stays "bound to the module as its vtable will point inside the module. Which mean that if we unload the module we have to destroy your variable" (`O3 Code/Framework/AzCore/AzCore/Module/Environment.h:35-51`).
- **Defold.** Native extensions are built by a cloud build server that produces "a project specific engine executable with all native extensions baked in" (`DD docs/en/manuals/extensions.md:18-22`). The entry points are `DM_DECLARE_EXTENSION(symbol, name, app_init, app_final, init, update, on_event, final)` (`:231-257`).
- **The Machinery.** APIs are "structs with function pointers". The `tm_api_registry_i` has `add`, `remove`, `first`, `next`, and allows several implementations of one interface (`TM little-machines-working-together-part-1`, Niklas Gray, 2017-05-16). The interface layer is C only, for a stable ABI and "more decoupling"; implementations may be C++ (same post). Each plugin exports uniquely named `load_xxx`/`unload_xxx`, "to link the plugins either statically or dynamically" (`TM little-machines-working-together-part-2`, 2017-06-05). "Header files (.h) cannot include other header files" (`TM physical-design`, 2017-04-03).

Costs and buys:

- Build-system-enforced dependencies (Unreal, Unity, Cargo, CMake) catch layering mistakes at compile time. Godot's convention-only layering has visible leaks.
- Fine-grained ordering hooks between units (Bevy before/after across plugins) let plugins interleave work, at the cost of brittle coupling to each other's internals. Flecs refuses that coupling for the sake of module swapping.
- A registry of C API structs (The Machinery) buys hot reload and multiple implementations. It costs one indirection per call and requires API versioning (`TM api-versioning`).

## 5. Concurrency: scheduling, threading and parallel-safety rules

| Engine | Model | Ordering | Rules imposed on code |
|---|---|---|---|
| Unreal | game thread + render thread (1–2 frames behind) + RHI; Task Graph and `UE::Tasks` | tick groups (`TG_PrePhysics`…`TG_PostUpdateWork`), tick prerequisites; Mass phases/groups | the render thread never touches `UObject`/`UPrimitiveComponent`; the game thread never touches a registered proxy; avoid waiting inside tasks |
| Unity GameObject | main thread; Job System with copies of blittable data | `[DefaultExecutionOrder]` | jobs see only blittable copies or NativeContainers; `[ReadOnly]`; safety system errors on conflicting schedules |
| Unity Entities | jobs over chunks | system groups, `[UpdateInGroup]`/`[UpdateBefore]`/`[UpdateAfter]` within a group | structural changes only on the main thread or via ECB; sync points |
| Godot | main thread; servers optionally on their own thread via command queues; `WorkerThreadPool`; process thread groups | tree order, process priority, thread-group order | `ERR_THREAD_GUARD`: nodes only touched from their thread group; `call_deferred`/`call_deferred_thread_group` across groups |
| Bevy | multi-threaded executor over declared access; optional pipelined render thread | schedules (First…Last), system sets, before/after | `Commands` deferred to `ApplyDeferred`; exclusive systems for `&mut World`; ambiguity detection opt-in |
| Flecs | pipeline of phases; multi-threaded systems split across workers; per-thread stages | phase, then declaration order (entity id) | world read-only during `progress()`; ops on stages are merged at sync points; annotate `[out]` for sync point insertion |
| O3DE | `AZ::Job`, TaskGraph, EBus thread policies | tick bus order constants (`TICK_PLACEMENT`…`TICK_UI`) | EBus single-threaded unless a mutex or queue policy is set; feature processors may run `Simulate`/`Render` in parallel |
| Stride | micro-threads (scripts), `Dispatcher.For*`, render phases | processor order; Collect/Extract/Prepare/Draw | Extract "should be mostly copies" |
| Fyrox | single-threaded scene update; task pool for loading | plugin then script order | no parallel scene access (rayon only in lightmap baking) |
| Defold | single-threaded loop; job system whose callbacks run on the main thread | component type priority; messages dispatched after each type | Lua only on the main thread |
| The Machinery | fiber job system; ECS systems with declared reads/writes | engine scheduling by masks | everything is a job; systems declare component access |

Evidence:

- **Unreal.** "The entire renderer operates in its own thread that is a frame or two behind the game thread." "The game thread can never touch the members of memory of an FPrimitiveSceneProxy after it is created and registered." "The rendering thread can never touch the memory of UPrimitiveComponent directly." `FRenderCommandFence` tracks render thread progress (https://dev.epicgames.com/documentation/en-us/unreal-engine/threaded-rendering-in-unreal-engine). On tick groups: "Each tick group will finish ticking every actor and component assigned to it before the next tick group begins". In `TG_DuringPhysics` "it is unknown whether physics data… is from the previous frame or the current frame" (https://dev.epicgames.com/documentation/en-us/unreal-engine/actor-ticking-in-unreal-engine). `UE::Tasks` shares the TaskGraph backend. Pipes run piped tasks sequentially, so "there's no need for any additional synchronization". "Waiting should be avoided if possible". Busy-waiting "is now deprecated in UE 5.5" because it "caused deadlocks regularly" (https://dev.epicgames.com/documentation/en-us/unreal-engine/tasks-systems-in-unreal-engine).
- **Unity.** "The job system sends each job a copy of the data… a job can only access blittable data types" (https://docs.unity.com/en-us/engine/6000.7/manual/scripting/programming-distribute-work-threads/job-system/overview). The safety system "tracks what reads or writes to any NativeContainer instance… if two independent scheduled jobs write to the same NativeArray… [it] throws an exception… when you schedule the second job" (NativeContainer page, §2). In Entities, "all structural changes must be made on the main thread using the world's EntityManager" (https://docs.unity3d.com/Packages/com.unity.entities@1.3/manual/concepts-safety.html). Structural changes "are the primary cause of sync points", and sync points "limit your ability to use all worker threads" (https://docs.unity3d.com/Packages/com.unity.entities@1.3/manual/concepts-structural-changes.html). A system group "updates its children in a sorted order on the main thread", and `UpdateBefore`/`UpdateAfter` apply "only… relative to direct children of the same system group" (https://docs.unity3d.com/Packages/com.unity.entities@1.3/manual/systems-update-order.html).
- **Godot.** Server calls are pushed onto `CommandQueueMT` when the server runs on its own thread, or run directly after `flush_if_pending` (`GD servers/server_wrap_mt_common.h:192-201`). Calls that return values use `push_and_ret` and block the caller (`:138-150`); in debug a warning reports calls "causing RenderingServer synchronizations on every frame" (`GD servers/rendering/rendering_server_default.h:128`). Physics runs on a thread when `physics/3d/run_on_separate_thread` is set (`GD modules/godot_physics_3d/register_types.cpp:42`, wrapper `GD servers/physics_3d/physics_server_3d_wrap_mt.h:63`). `is_accessible_from_caller_thread` allows access only from the owning process thread group, or from the main thread when no threaded processing happens (`GD scene/main/node.h:694-703`). Violations fail with "Use `call_deferred()` or `call_deferred_thread_group()` instead" (`:935-938`). The group docs say: "accessing most functions in nodes outside the thread group is forbidden" (`GD doc/classes/Node.xml:1076-1083`). `WorkerThreadPool` has tasks and group tasks with priorities (`GD core/object/worker_thread_pool.h:197-247`).
- **Bevy.** The multi-threaded executor "Runs the schedule using a thread pool. Non-conflicting systems can run in parallel" (`BV crates/bevy_ecs/src/schedule/executor/multi_threaded.rs:85`); each system records which systems' `component_access_set()` conflicts with it (`:65-67`). `ScheduleBuildSettings` sets `ambiguity_detection` (default `Ignore`) and `auto_insert_apply_deferred` (default true) (`BV crates/bevy_ecs/src/schedule/schedule.rs:1839-1861`). The main schedule runs First, PreUpdate, StateTransition, RunFixedMainLoop (FixedMain 0..n times), Update, SpawnScene, PostUpdate, Last. Rendering is a separate `SubApp` (`BV crates/bevy_app/src/main_schedule.rs:15-56`). On wasm32, `bevy_tasks` selects a single-threaded executor (`BV crates/bevy_tasks/src/lib.rs:16-30`).
- **Flecs.** "When calling `progress()` the world enters a readonly state in which all ECS operations… are enqueued as commands… each thread gets its own command queue." Sync points "are inserted automatically by analyzing which commands could have been inserted and which components are being read". A system that may enqueue commands for a component it does not match must say so with `[out] Transform()` (`FL docs/Systems.md:1084-1135`). Multi-threaded systems need `.multi_threaded()` plus `set_threads` (`:1305-1345`). In v4.2 "The world has no deferred mode, and stages always enqueue operations… Each application thread must use its own stage" (`FL docs/Manual.md:319-330`).
- **O3DE.** EBus "By default, all access is assumed to be single threaded and no locking occurs". Multithreaded buses must name a mutex type, and buses can opt into an event queue (`EnableEventQueue`) or lockless dispatch (`O3 Code/Framework/AzCore/AzCore/EBus/EBus.h:144-219`). TaskGraph tasks express ordering with `TaskToken` precedes/follows. A blocking `TaskGraphEvent` is "NOT recommended for the majority of tasks", only at "the edges of the computation graph" (`O3 Code/Framework/AzCore/AzCore/Task/TaskGraph.h:42-108`). Tick order constants run from `TICK_PLACEMENT = 50` to `TICK_UI = 2000` (`O3 Code/Framework/AzCore/AzCore/Component/TickBus.h:30-48`).
- **Stride.** Micro-threads are "many small execution contexts who cooperatively yield to each others" (`ST sources/core/Stride.Core.MicroThreading/Scheduler.cs:10-17`). Transform updates use `Dispatcher.ForBatched` (`ST sources/engine/Stride.Engine/Engine/Processors/TransformProcessor.cs:94-117`).
- **Defold.** Job system: "The process function performs the work and may run on a worker thread. The callback runs on the main thread and can interact with non-threaded systems (for example Lua)" (`DF engine/dlib/src/dmsdk/dlib/jobsystem.h:25-33`).
- **Fyrox.** `rayon` appears only in `fyrox-impl/src/utils/lightmap.rs:63` among `fyrox-impl`, `fyrox-graph` and `fyrox-ui` sources (searched).
- **The Machinery** wanted "all code will run as jobs; there shouldn't be any special controller/main threads". Its API is `run_jobs` plus `wait_for_counter`, "almost identical to Naughty Dog's design", and preallocates everything (`TM fiber-based-job-system`, Tobias Persson, 2017-03-27). ECS systems "declare which components it reads from and writes to", so they can be "schedule[d]… to run in parallel as long as no system is writing a component that another… reads" (`TM syncing-a-data-oriented-ecs`, Niklas Gray, 2019-06-08).

Talks (vendor engineers):

- **Naughty Dog, "Parallelizing the Naughty Dog Engine Using Fibers"**, Christian Gyrling, GDC 2015 (https://www.gdcvault.com/play/1022186/). Covers "the fiber-based job system… the overall frame-centric engine design, the memory allocation patterns… and our strategies for dealing with locks" (session abstract). The Machinery's job API is modeled on it (above).
- **Bungie, "Multithreading the Entire Destiny Engine"**, Barry Genova, GDC 2015 (https://www.gdcvault.com/play/1022164/). Abstract: "turning almost every part of our engine into a job graph, with only limited use of thread-based pre-emption… splitting our main game loop into special strings of jobs which we call 'job fibers'… [a] resource tracking system… verifies at runtime that all data accesses (reads, writes, creations and destructions) are valid and occur at safe times within the frame".
- **Mike Acton, "Data-Oriented Design and C++"**, CppCon 2014 (slides: https://github.com/CppCon/CppCon2014/tree/master/Presentations/Data-Oriented%20Design%20and%20C%2B%2B). Slide 29: "The purpose of all programs, and all parts of those programs, is to transform data from one form to another". Slide 40: "Where there is one, there are many". Slide 35: "If you don't understand the hardware, you can't reason about the cost of solving the problem".

Costs and buys:

- Thread-affine subsystems (render thread, server threads) buy pipelining with little change to gameplay code. They cost a frame or two of latency, synchronous round-trips (Godot `push_and_ret`) and a hard rule never to share memory. They need OS threads, which wasm32 lacks by default.
- Declared-access scheduling (Bevy, Unity, Mass, The Machinery) buys automatic parallelism and conflict detection. It costs nondeterministic order among unordered systems (§9) and access declarations that every system must keep accurate.
- Per-system data parallelism with a sequential pipeline (Flecs' default and luna's R2.3) is the simplest of the three. Derived: it keeps order fully defined and still scales with entity count, but systems that touch little data leave cores idle.

## 6. Data: world, scene, level and the asset pipeline

| Engine | Runtime world | Templates and overrides | Authoring → runtime |
|---|---|---|---|
| Unreal | `UWorld` with levels; World Partition; One File Per Actor in editor | CDOs/archetypes, Blueprints | cook; OFPA files "embedded in their respective Level files when cooked" |
| Unity GameObject | scenes | prefabs with overrides | AssetDatabase import |
| Unity Entities | `World`; entity scenes | baked prefabs | baking in the Editor ("Unity only bakes the data that has been modified") |
| Godot | `SceneTree` | `PackedScene` instancing and inheritance | import to `.godot/imported`, `.import` files, UIDs, threaded loading |
| Bevy | `World` (main + render sub-app) | BSN scenes with granular overrides; `DynamicWorld` | asset processor (`.meta` settings) |
| Flecs | world (+ stages) | prefabs via `IsA`; Flecs Script templates | scripts are data, reactive |
| O3DE | entities activated from spawnables | prefabs (authoring) | Asset Processor turns prefabs into spawnables; tickets own spawned entities |
| Stride | `Scene`/`SceneInstance` | prefabs | asset compiler (build engine) |
| Fyrox | `Scene` graph | `Model` prefabs; `InheritableVariable` tracks overrides | import options |
| Defold | collections (+ proxies) | collection/game-object files, factories | bob compiles to protobuf binaries; only reachable resources are built |
| The Machinery | ECS worlds from Truth assets | prototypes with an override bitmask | asset pipeline |

Evidence:

- Unity baking turns authoring data into runtime data "optimized for performance and storage efficiency". "Baking only happens in the Editor because it takes a lot of time and processing power". The output "is a set of files on the disk" that the application loads (https://docs.unity3d.com/Packages/com.unity.entities@1.3/manual/baking-overview.html).
- One File Per Actor "reduces overlap between users by saving data for instances of Actors in external files", and "All Actors are embedded in their respective Level files when cooked" (https://dev.epicgames.com/documentation/en-us/unreal-engine/one-file-per-actor-in-unreal-engine).
- Bevy's asset processor is "a 'build system' for assets" whose values are "Automatic… Configurable… Lossless… Deterministic" (`BV crates/bevy_asset/src/processor/mod.rs:1-25`). BSN scenes address "Composability" and "Granular overrides" (`BV crates/bevy_scene/src/lib.rs:2-16`). `DynamicWorld` saves part of a world (`BV crates/bevy_world_serialization/src/lib.rs:7-11`).
- The Machinery: "Any object in our data model can specify another object as its Prototype… inherit all the properties… unless a property is specifically overridden. The overridden bitmask keeps track" (`TM prototypes-in-the-machinery`, Jade Law, 2020-06-29).
- Fyrox: if an instance variable "hasn't been modified, then just take the new position from the 3D model". `DerefMut` "marks variable as modified" (`FY fyrox-core/src/variable.rs:110-121`, flags `MODIFIED`/`NEED_SYNC` at `:46-50`).
- Defold: "Unreferenced resources are not compiled" (`DD docs/en/manuals/bob.md:209`).
- Godot: `ResourceUID` maps stable ids to paths (`GD core/io/resource_uid.h:41-60`); `ResourceLoader` loads on threads (`GD core/io/resource_loader.h:151-152`).

Costs and buys:

- Separating authoring from runtime formats buys fast loads, platform-specific outputs and freedom to change the editor model. It costs a build step and the risk that the two drift apart. Bevy's processor states this as "the original asset plus the processing steps should be enough to regenerate the final asset".
- Per-property override tracking buys template updates that flow into instances. It costs a flag per property (Fyrox, The Machinery) and merge rules.

## 7. Subsystem boundaries: rendering, physics, audio and UI

| Engine | Pattern | Front end | Back end | Sync point |
|---|---|---|---|---|
| Unreal | proxy | `UPrimitiveComponent` | `FPrimitiveSceneProxy` in `FScene` (render thread) | dirty flags sent "at the end of the frame" |
| Godot | server | `Node` holding RIDs | `RenderingServer`, `PhysicsServer3D`, `AudioServer`, `TextServer`… | per call, queued when threaded; transform notifications flushed several times a frame |
| Bevy | render sub-world | main-world components | `RenderApp` world | `sync` (entity mapping) then `extract` (copy) every frame |
| O3DE | feature processor | component (e.g. `MeshComponentController`) | Atom feature processor via handle | component calls `SetTransform(handle, …)` on `OnTransformChanged` |
| Stride | processor + render feature | `EntityComponent` | render objects and `RenderFeature`s | Extract (copies) then Prepare |
| Fyrox | in-graph | scene nodes | renderer reads the `Graph`; physics stored in the graph | `NEED_SYNC` flags |
| Defold | component world | component instances | per-type world; render script draws by predicate | messages and update passes |
| The Machinery | interfaces + render graph | ECS components | plugins implement render and culling callbacks | jobs per viewport; mirror systems for physics |
| Unity Entities | ECS-native | components | Entities Graphics; Unity Physics reads and writes components | system order |

Evidence:

- **Unreal.** `MarkRenderStateDirty` marks "the render state as dirty - will be sent to the render thread at the end of the frame". `MarkRenderTransformDirty` and `MarkRenderDynamicDataDirty` work the same way. `DoDeferredRenderUpdates_Concurrent` "Uses the bRenderStateDirty/bRenderTransformDirty/bRenderInstancesDirty to perform any necessary work" (https://dev.epicgames.com/documentation/en-us/unreal-engine/API/Runtime/Engine/UActorComponent). "The game thread owns all AActor / UObject state… it is obvious who can modify what" (threaded rendering page, §5).
- **Godot** servers can be swapped: `register_server(name, create_callback)` and `set_default_server` (`GD servers/physics_3d/physics_server_3d.h:1044-1045`). Node3D keeps dirty bits for local, global and interpolated transforms and a `xform_change` list (`GD scene/3d/node_3d.h:86-100`). Notification is opt-in through `set_notify_transform` (`:336`). The SceneTree flushes transform notifications several times per physics and idle frame, around the message queue flush, before deletes are applied (`GD scene/main/scene_tree.cpp:639-740`). Layering leaks exist: `servers/` includes `scene/resources` headers (§4).
- **Bevy.** `SyncWorldPlugin` "is the first thing that runs every frame and it maintains an entity-to-entity mapping between the main world and the sub world" using `SubEntity`/`MainEntity`. It is "necessary preparation for extraction… which copies over component data" (`BV crates/bevy_extract/src/sync_world.rs:20-59`). `SyncToSubWorld` "should persist throughout the entity's entire lifecycle"; removing it despawns the sub-world entity (`:111-123`). With `PipelinedRenderingPlugin`, "the Nth frame's rendering can be run at the same time as the N + 1 frame's simulation"; sync and extract run on the main thread (`BV crates/bevy_render/src/pipelined_rendering.rs:99-130`). Render work runs in sets: ExtractCommands, PrepareAssets, PrepareMeshes, CreateViews, Specialize, PrepareViews, Queue, PhaseSort, Prepare… (`BV crates/bevy_render/src/lib.rs:184-230`).
- **O3DE.** A FeatureProcessor records "simulation state from the simulation job graph into a buffer that is isolated from the asynchronous rendering graph" (`O3 Gems/Atom/RPI/Code/Include/Atom/RPI.Public/FeatureProcessor.h:36-45`). `Simulate` "may not be called every frame" and "may be called in parallel with other feature processors". `Render` "is called every frame" and may run "in parallel with culling" (`:112-125`). The mesh component acquires a handle and forwards transforms, materials and lighting channels to it (`O3 Gems/AtomLyIntegration/CommonFeatures/Code/Source/Mesh/MeshComponentController.cpp:322-459`).
- **Stride.** `RenderSystem` will "extract rendering data from scene, determine effects and GPU states, compute and prepare data… and finally draw it". Extract "should be as fast as possible to not block simulation loop. It should be mostly copies, and the actual processing should be part of Prepare()" (`ST sources/engine/Stride.Rendering/Rendering/RenderSystem.cs:18`, `:108-111`).
- **Defold.** "What to render is controlled by render predicates. When to render a predicate is controlled in the render script" (`DD docs/en/manuals/render.md`, "Render pipeline"). Physics messages are "dispatched throughout the encompassing game object" (`DD docs/en/manuals/application-lifecycle.md:126-128`).
- **The Machinery, rendering.** Plugins extend rendering by implementing `tm_ci_render_i` / `tm_ci_shader_i` callbacks and injecting render graph modules. Viewports render in parallel jobs, and "the scheduling of the GPU work is completely decoupled from the scheduling of the CPU work" (`TM ecs-and-rendering`, Tobias Persson, 2018-10-23). Parallel rendering is "simply stop visiting the same renderable object more than once per frame. If we can guarantee that no one else is visiting the same object at the same time we can also safely mutate its state" (`TM simple-parallel-rendering`, 2017-09-18).
- **The Machinery, physics.** Mirroring ECS with a stateful physics engine needs creation, movement and deletion mirrored, so "the fundamental question is: how can we track changes in the ECS data in an efficient way?… Rendering, sound, UI and even basic scene tree updates all" need it (`TM syncing-a-data-oriented-ecs`). §8 has the options.
- **Unity Physics** "forgoes this caching in favor of simplicity and control", because cached state "complicates use cases like networking where you may want to roll back and forward physics state" (https://docs.unity3d.com/Packages/com.unity.physics@1.3/manual/design.html).
- **FrameGraph (Frostbite)**, Yuriy O'Donnell, GDC 2017 (https://www.gdcvault.com/play/1024612/; slides by DICE: https://www.slideshare.net/DICEStudio/framegraph-extensible-rendering-architecture-in-frostbite). Goals: "High-level knowledge of the full frame" and "Decoupled and composable code modules" (slide 12). Phases are setup, compile, execute (slide 19). "Render passes must declare all used resources" (slide 21). Compile "Cull[s] unreferenced resources and passes" (slide 26). Aliasing saved 570 MB at 4K (slides 57-58). Async compute is "Opt-in per render pass" with automatic lifetime extension (slide 30).

Costs and buys:

- A back end that only the subsystem touches (servers, proxies, feature processors) buys thread isolation, swappable implementations (Godot's physics server registry) and data layouts suited to the subsystem. It costs a second copy of state, a sync step with latency, and a translation layer for every property.
- A full second ECS world (Bevy) reuses the ECS machinery for render data. It costs an entity mapping per frame and an extract step whose cost grows with the number of synced entities.
- Derived: the boundary always sits where ownership changes, and the sync always happens at a defined frame point, not on each write. The Machinery's analysis and Unreal's "at the end of the frame" reach the same answer from opposite ends.

## 8. Change and invalidation tracking

| Engine | Granularity | Mechanism | Blind spots |
|---|---|---|---|
| Bevy | row | added/changed ticks per row; `Changed`/`Added`; `RemovedComponents`; hooks and observers | writes through raw pointers must set ticks |
| Flecs | table × component | counters compared with query cache; observers; monitors | `ensure` without `modified`, refs without `modified` |
| Unity Entities | chunk × component | change version bumped by write access | "whether or not you actually write" |
| Unreal | component | `bRenderStateDirty`/`bRenderTransformDirty`, sent at frame end; edit-time property change events | — |
| Godot | node | dirty bits + `xform_change` list; `NOTIFICATION_TRANSFORM_CHANGED`; `call_deferred` queue | opt-in per node |
| O3DE | entity | EBus notifications (`TransformNotificationBus`) | immediate, per handler |
| Stride | component set | processor add/remove callbacks; per-frame processing | — |
| Fyrox | property | `InheritableVariable` `MODIFIED`/`NEED_SYNC` | — |
| The Machinery | entity type / component | brute force by default; changelists per component per entity type; callbacks only for add/remove | — |

Evidence:

- **Unity:** "A system updates the version whether or not you actually write any component data… always specify read-only access when possible… change versions are stored at the chunk level… the query system excludes or includes whole chunks not individual entities" (https://docs.unity3d.com/Packages/com.unity.entities@1.3/api/Unity.Entities.ArchetypeChunk.GetChangeVersion.html).
- **Flecs:** "Changes are tracked at the table level… the mechanism has minimal overhead, and can be used to skip entities in bulk." It does not detect "Modifying a component obtained by `ensure` without calling `modified`" (`FL docs/Queries.md:3314-3335`). "When two observers match the same event, the order in which they are executed is undefined" (`FL docs/ObserversManual.md:2245`).
- **Bevy** offers four reactions: hooks ("inherent constructors and destructors"), observers, `RemovedComponents` and the `Added` filter (`BV crates/bevy_ecs/src/lifecycle.rs:1-20`).
- **The Machinery's conclusions** (`TM syncing-a-data-oriented-ecs`):
  - Brute force, optionally with a dirty or version flag and a hierarchical flag tree for O(log N), "should be the default go-to solution for most change tracking problems".
  - Orchestrated notification "requires special knowledge about components" and does not fit "a generic engine that can be extended with new components and new systems through plugins".
  - Callbacks happen immediately, which avoids out-of-sync raycasts, but "if we have a callback system, that reasoning [declared reads/writes] goes out the window". Deferring them reintroduces the sync window.
  - Changelists "per changed component for each entity type" need no extra synchronization because writers of one component never run at the same time.
  - A "Changing" marker component multiplies entity types and moves data.
  - The engine keeps `add_component`/`remove_component` callbacks for setup and teardown, and uses callbacks for parent-child transforms, about which the author is "not super happy".

Costs and buys:

- Row ticks (Bevy, luna) are exact but cost a `u32` per row per column and a scan of matched tables.
- Chunk or table versions (Unity, Flecs) cost almost nothing but are coarse. A single write marks a whole chunk.
- Logs (The Machinery's changelists, luna's change logs) make the reader's work proportional to changes, not to entity count, which is what GPU upload and physics mirroring need.
- Callbacks make changes visible immediately but break parallel reasoning and ordering.

## 9. Determinism

| Engine | Core ordering | Simulation determinism | Stated scope |
|---|---|---|---|
| Unreal | tick groups ordered; parallel within a group | Chaos: vehicles "improves the determinism"; resimulation mode for networked physics | not stated |
| Unity Entities | system groups sorted | Unity Physics "completely deterministic", stateless | not stated |
| Unity jobs | safety system enforces deterministic NativeContainer access | — | dependency-ordered jobs |
| Godot | tree order, priorities | no general guarantee; per-feature flags (AnimationTree, IK) | — |
| Bevy | schedule build is deterministic; multi-threaded executor can reorder unconstrained systems | `FixedHasher`; ambiguity detection; shuffle seed for testing | — |
| Flecs | systems by entity id | observer order undefined | — |
| Defold | component-type priority | update order inside a type unspecified | — |
| Stride | — | Bepu: optional deterministic step with multithreading | "locally" |
| Jolt (luna's reference) | — | same-binary determinism by default; cross-platform mode | see [jolt-architecture.md](jolt-architecture.md) |
| Overwatch | — | netcode "leverages determinism to achieve responsiveness and precision" | — |

Evidence:

- **Bevy.** A test asserts "Without a shuffler, schedule building is totally deterministic (but arbitrary)" (`BV crates/bevy_ecs/src/schedule/schedule.rs:3030`). The debug-only `shuffle_seed` randomizes order to find missing constraints. The docs warn that "the MultiThreadedExecutor allows systems to run out-of-order if the 'next' system has a conflict with a currently-running system" (`:1870-1888`). `FixedHasher` is a "Deterministic hasher based upon a random but fixed state" (`BV crates/bevy_platform/src/hash.rs:14-33`). Task output order "is non-deterministic if you spawn from within tasks" (`BV crates/bevy_tasks/src/task_pool.rs:263-268`).
- **Flecs:** "A pipeline by default orders systems by their entity id, to ensure deterministic order" (`FL docs/Systems.md:671`).
- **Unity:** the safety system enforces "rules on the use of NativeContainers that makes them behave in a deterministic way across multiple jobs and threads". A dependency between writers "guarantees that the jobs always execute in a consistent order" (NativeContainer page, §2).
- **Unreal Chaos:** Chaos "provides asynchronous physics simulation and networked physics". Resimulation is "designed to make physics Pawns possible in multiplayer through client prediction of physics" (https://dev.epicgames.com/documentation/en-us/unreal-engine/physics-in-unreal-engine).
- **Stride Bepu:** an option for "a deterministic time step when using multithreading… additional time is spent sorting constraint additions", which "can only affect determinism locally- different processor architectures may implement instructions differently" (`ST sources/engine/Stride.BepuPhysics/Stride.BepuPhysics/BepuSimulation.cs:129-132`).
- **Defold:** "The order in which game object component `update()` functions are called is unspecified" (`DD docs/en/manuals/application-lifecycle.md:123`); `init()` order is unspecified as well (`:49`).
- **Godot:** `doc/classes` documents determinism only for single features (`AnimationTree.deterministic`, `IterateIK3D.deterministic`, `AStar3D` tie-breaking); there is no engine-wide statement (searched `GD doc/classes/*.xml`).
- **Overwatch:** Timothy Ford, "'Overwatch' Gameplay Architecture and Netcode", GDC 2017 (https://www.gdcvault.com/play/1024001/). The abstract: ECS "to curtail complexity", and "how this networked simulation works, and how it leverages determinism". Only the abstract was read.

Costs and buys:

- Determinism needs fixed order in three places: system order, intra-system merge order, and id allocation and hashing. Engines that schedule by declared access (Bevy) give up the first unless the user adds constraints.
- Stateless physics (Unity Physics) makes rollback trivial. It costs the warm-starting and contact caches that give speed and robustness. Jolt keeps the caches and saves them in its state instead ([jolt-architecture.md](jolt-architecture.md)).

## 10. Hot reload

| Engine | Code reload | How state survives | Restrictions |
|---|---|---|---|
| Unreal | Live Coding patches binaries; optional reinstancing; Hot Reload as fallback | objects stay; reinstancing replaces instances | "large-scale changes… will behave unpredictably"; constructor values don't update; not on consoles or mobile |
| Unity | domain reload (Mono) | serialize, reload, deserialize | with domain reload off, statics and static events persist and must be reset |
| Godot | GDScript reload; GDExtension reload (editor only) | storage properties saved and restored | only `reloadable = true` extensions |
| Bevy | hotpatching (subsecond, `dx serve --hot-patch`); asset hot reload | same process; systems refreshed | function bodies; dev feature |
| Flecs | Flecs Script reload | scripts are data | — |
| O3DE | no per-gem reload API; asset reload via Asset Processor | — | — |
| Stride | Game Studio assembly reload | scripts serialized to YAML, recreated, references fixed | — |
| Fyrox | Rust dylib plugins reloaded | plugin-owned scene content serialized with `Visit` and restored | "strongly advised not to use it in production"; same compiler |
| Defold | Lua scripts and resources reloaded live | Lua `self` state kept; `on_reload()` called | no `init()` re-run |
| The Machinery | DLL reload: load new with `reload`, then unload old | plugin state struct `memcpy`'d; objects stay in memory | layout changes break it; method pointers in objects must be patched |

Evidence:

- **Unreal Live Coding** "can rebuild your application's C++ code and patch its binaries while the engine is running". "Large-scale changes to code, such as new functions, new sets of variables, or dramatic re-factors, will behave unpredictably". "Values set in the constructor… will not update in existing instances". It "is not available when launching on consoles and mobile devices" (https://dev.epicgames.com/documentation/en-us/unreal-engine/using-live-coding-to-recompile-unreal-engine-applications-at-runtime).
- **Unity:** with domain reload off, "Static variables keep their values between Play mode sessions", "Static events keep their registered subscribers", and "you must reset state in your code". The generator does not "re-run the type's static constructor" (https://docs.unity.com/en-us/engine/current/manual/programming-environment/code-reload-serialization/code-reload/code-reloading-editor/domain-reloading).
- **Godot:** `prepare_reload` walks every instance of every extension class. It stores each `PROPERTY_USAGE_STORAGE` property that differs from the default, keyed by `ObjectID` (`GD core/extension/gdextension.cpp:924-965`). Reload requires `reloadable` in the `.gdextension` file (`GD core/extension/gdextension_library_loader.cpp:217`, `:378`) and is enabled only in the editor (`GD main/main.cpp:2221-2224`, under `TOOLS_ENABLED`).
- **Bevy:** "All systems are automatically hot patchable"; arbitrary functions use `bevy::dev_tools::hotpatch::call` (`BV examples/ecs/hotpatching_systems.rs:1-15`). A `HotPatched` message and a `HotPatchChanges` resource signal patches (`BV crates/bevy_ecs/src/lib.rs:141-153`). Asset hot reload uses the `file_watcher` feature (`BV crates/bevy_asset/src/lib.rs:55-63`).
- **Stride:** `LiveAssemblyReloader` unregisters and unloads assemblies, then recreates scripts and fixes "script references in live objects" before deserializing, so "script reference cycle will work". It serializes "live component variables" with YAML, then disposes old components "and their MicroThread" (`ST sources/engine/Stride.Debugger/Debugger/LiveAssemblyReloader.cs:37-135`).
- **Fyrox:** dynamic plugins are "strongly advised not to use… in production builds… it could be unsafe if different compiler versions are used" (`FY fyrox-impl/src/plugin/dylib.rs:40-42`). `reload_plugin` collects plugin-owned scene state, removes the plugin's script, node and widget constructors, and drops the visitor first to keep "destructors from the previous version of the plugin" from running. It then re-registers the plugin and deserializes (`FY fyrox-impl/src/engine/mod.rs:2491-2620`).
- **Defold:** "hot reloading does not alter the execution of the lifecycle functions. There is no call to `init()`". Scripts may define `on_reload(self)` (`DD docs/en/manuals/hot-reload.md:67`, `:108-113`).
- **The Machinery** (`TM dll-hot-reloading-in-theory-and-practice`, Niklas Gray, 2017-08-14):
  - Objects are function pointers plus opaque instance data, so plugins "have to keep track of all the objects… so we can go through them later, which is a bit painful".
  - Full serialization "is arguably 'the right way to do it'… even changing the memory layout", but needs reflection and handles.
  - They instead `memcpy` one plugin state struct and leave objects in place, accepting that "hot reload breaking" on layout change.
  - Plugins choose whether to support reload ("We don't require plugins to be hot-reloadable") (`TM little-machines-working-together-part-2`).

Costs and buys:

- Patch-in-place (Live Coding, subsecond, The Machinery) keeps every object and pointer and is fast. It cannot change layouts and leaves stale state behind.
- Serialize-and-rebuild (Unity, Stride, Fyrox, Godot) survives layout changes when names match. It needs full reflection and handle-based references, and takes longer.
- Derived: both camps forbid the same things: state in statics, pointers into the unloaded image (vtables, closures, interned strings) and layout changes without a migration.

---

## 11. Constraints each engine imposes on engine developers

**Unreal Engine 5**
- Every engine type that the GC, editor, serializer or network must see is a `UObject`/`USTRUCT` with `UPROPERTY` members; raw pointers are invisible to GC.
- Each module declares public and private dependencies in `Build.cs`; headers in `Private` are module-internal.
- Game and render threads never share memory: proxies are created and sent, and dirty state is sent at frame end.
- Work belongs to a tick group with explicit prerequisites; tasks must not wait in the middle.
- Mass processors are stateless, declare queries, and run in phases and groups; structural changes go through the command buffer.

**Unity (GameObject and Entities)**
- Engine API calls stay on the main thread; jobs receive blittable copies or NativeContainers.
- Entities components are unmanaged; structural changes happen only on the main thread or through command buffers, and cause sync points.
- Systems are ordered only within their group; creation order needs `CreateBefore`/`CreateAfter`.
- Request write access only when writing, since it bumps chunk versions.
- With domain reload off, code must reset its own static state.

**Godot 4**
- Classes register methods and properties in `ClassDB`; saved state must be `PROPERTY_USAGE_STORAGE` properties.
- Subsystems are servers behind RIDs that support a threaded command queue; avoid calls that return values every frame.
- Nodes are touched only from their process thread group; otherwise use deferred calls.
- Modules register at init levels; layering (core < servers < scene) is by convention.
- Reloadable extensions keep restorable state in storage properties.

**Bevy**
- Systems declare access through their parameters; `&mut World` work is exclusive.
- Structural changes go through `Commands`, applied at automatic or manual sync points.
- Rendering code runs in a separate render world fed by sync and extract; render data must be extracted every frame.
- Plugins configure the app during `build`/`finish`; they are never removed.
- Order is explicit via sets and before/after; unordered conflicting systems may run in any order.

**Flecs**
- Systems run in phases; within a phase, by declaration order. Ordering is controlled per module, never per system.
- During `progress()` the world is read-only; mutations go to per-thread stages merged at sync points; annotate writes the pipeline cannot see.
- Change detection misses writes through `ensure`/refs unless `modified` is called.
- Observer order is undefined.

**O3DE**
- Components declare provided, required, dependent and incompatible services; activation order follows them.
- Every type reflects into Serialize, Edit and Behavior contexts.
- EBus buses are single-threaded unless they declare a mutex or queue policy.
- Render-facing components talk to feature processors through handles; `Simulate`/`Render` must tolerate parallel calls.
- Globals shared between modules go through `AZ::Environment`, which cannot keep vtables from unloaded modules.

**Stride**
- Logic attaches through processors bound to component types, or scripts run as micro-threads.
- Render data is extracted as copies and processed in Prepare.
- Serializable types carry `[DataContract]`, and serializers are generated at build time.

**Fyrox**
- Objects live in pools and refer to each other by generational handles.
- Every type is `Reflect + Visit`; plugin reload depends on it.
- Scene access is single-threaded.

**Defold**
- Engine features are component types with registered hooks and a global update priority.
- Gameplay communicates by queued messages, which are dispatched after each component type's update and repeatedly until the queue is empty or a pass limit is reached (`DD docs/en/manuals/message-passing.md:206-208`).
- Native code is a statically linked extension; Lua runs only on the main thread.

**The Machinery**
- Interfaces are C structs of function pointers in a registry; headers include no other headers.
- Everything runs as jobs; ECS systems declare component reads and writes.
- Change tracking defaults to brute force or changelists; callbacks only for add and remove.
- A hot-reloadable plugin keeps its state in one struct and patches its objects' method pointers.

**Talks (Naughty Dog, Bungie, Frostbite)**
- Fibers and jobs everywhere, with lock strategies (Naughty Dog).
- Every data access is validated at runtime against frame timing (Destiny).
- Render passes declare every resource in setup and render only in execute (FrameGraph).

---

## 12. Implications for luna

luna's goals (R11.1): an archetype ECS with POD components and parallelism by id and row range, hot-plug modules, a GPU-driven render graph on Vulkan and WebGPU, a C ABI for scripting, agent-first MCP, wasm32, and determinism. luna already has these, from `docs/design/ecs.md`, `docs/design/modules.md` and ADRs 0001, 0004, 0005 and 0006:

- `ComponentDesc` with a closed set of scalar kinds.
- Sequential stages with row-range parallelism inside a system.
- Commands applied in chunk order.
- Per-row ticks plus change logs.
- Blobs and event channels.
- Hot modules that keep no state and speak integers and JSON.
- A static `luna.physics` module over a Jolt-modeled `PhysicsWorld`.

Each item below is judged against those goals, not copied from one engine.

### What fits

1. **Components as a data schema, not class reflection.** Flecs meta, Defold DDF, Unity's unmanaged components and Mass fragments ("data-only") all describe layout, not behavior, and only this form crosses a C ABI, wasm memory and an MCP JSON view unchanged (§3). luna's `ComponentDesc` is already this. The paradigm should make it the only reflection layer: editor, save files, MCP, scripts, reload migration and network all read it. That means keeping the kind set closed and growing it only with data shapes, such as fixed arrays (`count` exists) or named enums. It never grows methods.
2. **Generational ids at every boundary.** Every surveyed engine that crosses an ownership or thread boundary does so with ids: Godot RIDs, Unreal proxies, Fyrox handles, O3DE handles to feature processors, Jolt `BodyID` (§2, §7). The rule should be: a value stored in a component, a blob, an event or a subsystem table refers to anything outside itself by `Entity` or by a typed generational id, never by pointer or index into another module's memory. luna's `BodyId` already shares `Entity`'s layout.
3. **A fixed pipeline of phases, ordered per module, not per system.** Flecs argues that per-system dependencies across modules "could break easily every time you update a module" (`FL docs/DesignWithFlecs.md:182`). That is exactly the hot-reload case. luna's fixed stages and insertion order match. The paradigm should define what each stage is for, the way Flecs documents OnLoad…OnStore and Unreal documents what each tick group may assume. Cross-module ordering should come only from stage membership and module dependency order.
4. **Declared access for every system, Rust and C alike.** Hot-module systems already declare terms in JSON (`docs/design/modules.md`). Static modules get `&mut World` and declare nothing. Unity's safety system, Bevy's access sets and Destiny's resource tracking show the payoff of declaring: conflicts found when work is scheduled, not when data is corrupted. Declarations would give three things:
    - debug-time validation that a system touched only what it declared;
    - MCP introspection of who reads and writes what (`module.list` could show it);
    - a later option to run independent systems in parallel without changing R2.3's default.
5. **Deferred structure, merged in a fixed order.** All ECS engines defer structural changes (§5). luna applies per-chunk command buffers in chunk order, so results do not depend on the thread count. That is stronger than Bevy (executor order varies) and Flecs (stages merge per thread). Keep it as a paradigm rule: no structural change is visible inside the system that issued it.
6. **Subsystems as back-end stores fed by change logs, with the World as the source of truth.** Every engine separates the subsystem's private store from the front end and syncs at a frame point (§7). The Machinery's analysis picks polled per-component changelists over callbacks for an extensible engine (§8). luna's `track_changes`/`read_changes` is that design. The paradigm should say:
    - persistent and observable state lives in components and blobs;
    - a subsystem may keep private derived stores (GPU slot buffers, broadphase trees, glyph atlases);
    - those stores are rebuilt from the World plus change logs at the subsystem's stage;
    - they hold `Entity` keys back to the World.

    For physics (R11.3), this splits Jolt's state in two. Data that must survive save, rollback and module reload (bodies, motion, constraints, and contact and warm-start caches if bit-exact rollback must survive a reload) belongs in the World as components or blobs. Rebuildable acceleration data (broadphase, islands) stays module-private. The design ticket decides the exact split.
7. **Logs for "follow the changes" work, ticks for "since I last ran" queries.** Unity and Flecs show coarse versions are cheap but force full-chunk work. Bevy shows exact ticks cost a scan (§8). The GPU-driven renderer's "upload only what changed" (R5.3) and physics mirroring both need work proportional to changes, which logs give. luna has both mechanisms. The paradigm should say which one each subsystem uses, and that writes from C or scripts are stamped when the column is handed out (luna already does this). That avoids Flecs' `ensure`-without-`modified` blind spot.
8. **Hot reload by keeping all state in the World.** Patch-in-place engines break on layout change, and serialize-and-rebuild engines need full reflection (§10). luna's ADR 0001 (hot modules keep no state) avoids both. There is nothing to transfer, because state never left the World. That is simpler than The Machinery's `memcpy` and Fyrox's `Visit` round trip. Godot and Unity show the next step: when a layout changes, migrate by field name. `ComponentDesc` lists fields by name and kind, so a reload that changes a layout could copy matching fields instead of failing with `LayoutMismatch`. Unity's static-reset rule and Unreal's constructor warning confirm the existing rule 2 (statics only for caches rebuilt in `load`).
9. **Swappable implementations: data contract separate from behavior.** Flecs' `components.*` / `systems.*` split (`FL docs/DesignWithFlecs.md:185`) and Godot's server registry show how to swap an implementation without touching users. For luna, the module that registers a component, its channels and its blob names is the contract. Modules that run systems over them are implementations. Reloading or swapping an implementation never unregisters the contract, which matches luna's "data stays" unload rule.
10. **Authoring and runtime formats separated by an offline build.** Unity baking, O3DE spawnables, Bevy's asset processor and Defold's bob all compile authoring data into runtime formats (§6). `luna-vgeo`'s offline builder already does this for meshes. The paradigm can extend it to scenes: a scene is a set of entities in POD components plus blobs, built offline, spawned by id. Templates should use an override bitmask per instance (The Machinery, Fyrox), since a bitmask is POD and diffable by MCP.
11. **Engine services as host-owned, versioned C API tables.** The Machinery's registry of C structs, O3DE's `Interface<T>` and Unreal subsystems all give modules typed access to engine services. luna forbids module-to-module calls (rule 3), and capabilities are JSON and too slow for per-frame calls (a gameplay raycast, say). Following The Machinery's prefix-versioned structs (luna's `LunaHostV1` already has a `size` field), the host can expose per-subsystem function tables that it owns. Modules may call the engine through them, but never each other. This keeps R3.3 and gives scripts (R7.2) a fast path.
12. **Data parallelism that degrades to serial.** The surveyed designs that work on wasm32 without threads: Bevy's single-threaded executor on wasm, The Machinery's Emscripten port (`TM compiling-the-machinery-with-emscripten-part-1`, 2021-11-11) and Defold's main-thread loop. They are the ones whose parallelism is data-parallel, not thread-affine. luna's rayon row ranges and Jolt-style batch jobs run unchanged serially. Keep parallelism a property of the work split, never of which thread owns a subsystem.
13. **Remote access through reflection.** Flecs' REST API and Bevy's `bevy_remote` drive the engine from outside through reflected data, as luna's `ecs.*` capabilities do. The paradigm should make every registered component, channel and blob reachable through the generic capabilities automatically. Module capabilities then cover only verbs (R6.4).
14. **Determinism as a checklist, not an emergent property.** No surveyed core guarantees it (§9). Engines that care pin order in specific places. For luna, the places to pin are:
    - stage and insertion order, which requires deterministic module load order;
    - chunk-ordered command merge (done);
    - event order (done: chunk order);
    - hashing with fixed seeds (Bevy's `FixedHasher`);
    - physics (done, `docs/design/physics.md`).

    One gap: `docs/design/ecs.md` states that "which index a parallel task receives depends on thread timing". Entity ids from parallel `Commands::spawn` are therefore not deterministic. Replays and rollback that compare or store ids would need reservation in chunk order, for example per-chunk id ranges assigned before the parallel loop.

### What does not fit

1. **GC'd object graphs (Unreal `UObject`).** Liveness depends on pointer reachability, which cannot be traced across a C ABI or into wasm linear memory, and finalization timing is not deterministic. luna's explicit despawn plus generational ids gives the same safety without a collector.
2. **Class hierarchies with virtual dispatch as the extension model** (Godot `Node`, Unity `MonoBehaviour`, O3DE `AZ::Component`). Vtables live in the module image. O3DE's own `Environment` documents that such objects must be destroyed when their module unloads (`O3 .../Environment.h:47-51`). This contradicts hot unload with "data stays". ADR 0004 already applies this to widgets; the paradigm extends it to every subsystem.
3. **Immediate callbacks and synchronous message dispatch for change propagation** (EBus notifications, Godot signals, Defold's multi-pass message dispatch). They break the declared-access reasoning that makes row-range parallelism safe (The Machinery, §8), their order is undefined (Flecs observers), and they couple modules through function pointers (rule 3). ADR 0005's event channels and change logs cover the same needs. Lifecycle hooks for setup and teardown remain acceptable only as deferred work run at a stage boundary.
4. **A render thread or server thread with a command queue as the core model** (Godot `RenderingServer`, Unreal's game/render split). wasm32 has no threads by default (R1.2). Synchronous round-trips stall (Godot `push_and_ret`). A GPU-driven renderer (R5.3) has little CPU work to hide. Frame pipelining can still be added later on native as an optimization, provided render inputs are already extracted copies (point 6 in "What fits").
5. **A second ECS world for rendering** (Bevy's render sub-app). It duplicates entities and needs a per-frame entity mapping and extract. In luna, the renderer's persistent GPU instance slots are already the "render world", fed by change logs. A second CPU-side ECS adds a copy without a consumer.
6. **A multi-threaded system scheduler as the default.** R2.3 keeps the scheduler sequential. Bevy shows the cost: order varies whenever constraints are missing, and ambiguity detection is off by default. Flecs shows sequential phases plus parallel systems scale. Declared access (point 4 in "What fits") keeps parallel scheduling possible without making it the paradigm.
7. **Fine-grained before/after edges between systems of different modules** (Bevy sets, Unity `UpdateBefore`, Mass `ExecuteBefore`). They tie modules to each other's internals and break when an implementation is reloaded or swapped. Use stages, plus sub-stages owned by the core if needed.
8. **Rust-ABI plugins and in-place code patching as the module contract.** Fyrox's Rust dylibs need the same compiler. Unreal Live Coding and Bevy's subsecond hotpatching cannot change layouts and are dev tools. luna's C ABI with no module state already gives a stronger contract. A patch-in-place dev loop could still be offered for static modules during development, outside the paradigm.
9. **Fibers.** Naughty Dog's and The Machinery's job systems depend on stack switching, which has no safe Rust equivalent and is unavailable on wasm32. luna's work is data-parallel (row ranges, Jolt batches), which rayon's work stealing serves without suspending jobs.
10. **Globals and singletons shared between modules** (O3DE `AZ::Environment`, Godot engine singletons, O3DE `Interface<T>` raw pointers that "outlive cached references"). They hold pointers across module lifetimes, which R3.3 forbids. Engine singletons belong in the World as resources, or in host-owned API tables.
11. **Callbacks for transform hierarchies.** The Machinery kept them for immediate child updates and calls the result "ugly" (§8). luna should propagate hierarchies in a dedicated stage over POD parent links, accepting one well-defined point where world transforms become valid, the way Unreal documents what each tick group may assume.
12. **Script-per-object update models** (Godot `_process`, Unity `Update`, Fyrox `ScriptTrait`, Stride `AsyncScript` micro-threads). Per-object virtual calls do not batch into row ranges, and coroutine state lives on stacks that a hot reload cannot keep. Scripting for luna (R7.2) should register systems over queries through the C API, as the ABI already allows. Per-entity convenience APIs, if wanted, should be thin layers over a system, with any coroutine state stored in components.

### Questions this leaves for the paradigm design

- What each stage guarantees (inputs valid, outputs produced), stated per stage like Unreal's tick groups.
- Whether static Rust modules must declare access, and how violations are reported in debug builds.
- Which physics state is World data and which is a rebuildable private cache, given bit-exact rollback (R9.0) and module disable and enable (R9.2).
- Whether layout changes on reload migrate by field name or keep failing with `LayoutMismatch`.
- The shape of host-owned subsystem API tables (versioning, wasm import names, what each stage may call).
- Deterministic entity id reservation for parallel spawns.
