# Research: multiple Worlds per App

> **Outcome:** luna keeps one World. Replay will be a future module on one World (ADR 0026). This research stays as the reference for that decision.

This research serves map #206 and ticket #207: one luna App holds several ECS Worlds, each with its own entities, components, symbols, schedule, time, fixed step and snapshots, while App-wide services are shared, and Worlds are created and destroyed at run time. Replay is not built now, but it will later be a replay World beside the live one, so this document also records what replay needs from the mechanism. Sources read: Flecs v4.2.0 (source and docs), Bevy v0.20.1 (source and GitHub issues), Unity Entities 1.3 and Netcode for Entities 1.3 (manuals and API reference), Unreal Engine 5.8.4-release (source and docs), Godot 4 stable docs, the GDC 2017 talks on Overwatch (Timothy Ford's video, Philip Orwig's session page), Photon Quantum 3 docs, and, as cheap extras, EnTT v4.0.0, Arch v2.1.0 and DefaultEcs 0.17.2.

Notes: researched 2026-11-09. Unreal source links point into Epic's GitHub repository, which needs a GitHub account linked to an Epic account. The Overwatch talk has no text version. Its content here comes from the auto-generated captions of the official GDC upload, cited by timestamp. "Not verified" marks a claim no primary source confirmed.

---

## TL;DR

- **No engine with a compact entity id puts a world id in it.** Flecs, Bevy, Unity Entities, EnTT and Quantum all use index + generation only. The only exceptions are two C# libraries (Arch and DefaultEcs) that add a world index so that `entity.Get<T>()` works. Arch recycles world indices with no generation, so a stale entity can silently address a newer World. Engines guard at other points instead. Bevy checks `WorldId` when cached query or system state is used, and Unity's `MoveEntitiesFrom` throws when given a query from another World. Data copied between Worlds goes through an explicit remap (Bevy `MapEntities`, Unity `EntityRemapInfo`) or a link component (Bevy `MainEntity`/`SubEntity`). luna should keep `Entity` world-free. Its 53 bits are already full (32 index + 21 generation), and a replay World restored from a snapshot *needs* the same ids as the live World.
- **The per-World vs shared split is the same everywhere.** Each World owns entities, systems, time, physics space, render scene and navigation. Shared across Worlds: the device and window, the asset loader and asset bytes, and the editor/tool host. Unreal names the split in its subsystem lifetimes (Engine, GameInstance, World). Godot names it in its servers, which are shared but hold one space or scenario per world.
- **Assets are shared, not copied.** Bevy shares one `AssetServer` by `Arc` across sub-apps. Godot loads a resource once per process. Quantum keeps the asset database outside the frame and immutable. Unreal's replay duplication explicitly leaves `StaticLevels` unduplicated "to save memory". In luna, assets are entities with blobs inside the World. That means every snapshot and every second World copies them. This is the one place where the multi-World goal pushes against the current model (Synthesis c).
- **Replay is "a second World fed recorded input", in every engine that has one.** Overwatch adds "a second pristine ECS world" for the kill cam and feeds it the network stream "as if it came off the wire". Unreal plays a replay into a duplicated level collection with its own `DemoNetDriver` while the live levels keep ticking, hidden. Quantum runs instant replays in "an auxiliary QuantumRunner" seeded from periodic snapshots (default 3 s, 1 snapshot/s). What replay needs from luna: cheap World creation from a snapshot, a per-World step clock that can run faster or slower than real time, a recorded `StepInput` stream as the World's only input, the same module set and asset content, per-step checksums, a way to keep a replay World's side effects away from App services, and render/audio focus switchable between Worlds.
- **Tools pick a World explicitly.** Unreal routes through `FWorldContext` and "world context objects". Unity's Entities Hierarchy has a world drop-down. Flecs runs one REST server per world, as a world singleton. Bevy's remote protocol has no world parameter: a method is registered on the main app or the render sub-app. luna's four MCP tools should take an optional `world` and default to a focused World.

---

## 1. Flecs (v4.2.0)

**Several worlds in one process.** `ecs_world_t` is "the container for all ECS data". The header says: "Applications can have multiple worlds … Worlds are isolated from each other, and can have separate sets of systems, components, modules" ([flecs.h L418-441](https://github.com/SanderMertens/flecs/blob/v4.2.0/include/flecs.h#L418-L441)).

**Component ids are per world, and that causes trouble with statics.** The same comment warns that with overlapping components it is "common … to use the same component IDs across worlds, which can be achieved by declaring a global component ID variable". It also warns that "Component ID conflicts between worlds can occur when a world has already used an ID for something else". The fixes it lists are to register the same components in the same order in every world, or to pre-register them in a dummy world ([flecs.h L423-436](https://github.com/SanderMertens/flecs/blob/v4.2.0/include/flecs.h#L423-L436)). In C, a module's components are `ECS_COMPONENT_DECLARE` globals, so a module's statics are process-wide, not per world ([Manual, Modules](https://github.com/SanderMertens/flecs/blob/v4.2.0/docs/Manual.md#L214-L262)). The C++ API has the addon `FLECS_MULTI_WORLD`, "Support C++ component ids across multiple worlds" ([flecs.h L240](https://github.com/SanderMertens/flecs/blob/v4.2.0/include/flecs.h#L240)). With it, each C++ type gets a process-wide index, and each world stores its own index→id table (`flecs_component_ids_set(world, index(), id)`). Without it, one static `s_id` is shared ([component.hpp L156-205](https://github.com/SanderMertens/flecs/blob/v4.2.0/include/flecs/addons/cpp/component.hpp#L156-L205)).

**Modules are imported per world.** `ecs_import` "will load a module. The module name will be used to verify whether the module was already loaded" (in this world), and module contents become children of the module entity ([module.h L27-49](https://github.com/SanderMertens/flecs/blob/v4.2.0/include/flecs/addons/module.h#L27-L49)). In C++, `world.import<T>()` constructs the module object and stores it as a component on the module entity (`world.emplace<T>(world)`), so a C++ module's instance state is per world ([module impl.hpp L13-36](https://github.com/SanderMertens/flecs/blob/v4.2.0/include/flecs/addons/cpp/mixins/module/impl.hpp#L13-L36)).

**Pipeline and time are per world.** `ecs_progress(world, delta_time)` "progresses the world by running all systems". With 0 it measures time itself ([pipeline.h L170-190](https://github.com/SanderMertens/flecs/blob/v4.2.0/include/flecs/addons/pipeline.h#L170-L190)). `ecs_set_pipeline` sets the pipeline per world ([pipeline.h L148-157](https://github.com/SanderMertens/flecs/blob/v4.2.0/include/flecs/addons/pipeline.h#L148-L157)). `ecs_world_info_t` holds `delta_time`, `time_scale`, `world_time_total` and `frame_count_total` per world ([flecs.h L1525-1540](https://github.com/SanderMertens/flecs/blob/v4.2.0/include/flecs.h#L1525-L1540)).

**Stages are not worlds.** A stage is a deferred command queue on one world. You get it with `ecs_get_stage(world, i)`, and its count is set with `ecs_set_stage_count`, "typically used for applications with multiple threads, where each thread gets its own queue". `ecs_readonly_begin` makes the world immutable, and `ecs_readonly_end` merges the stages ([flecs.h L2120-2213](https://github.com/SanderMertens/flecs/blob/v4.2.0/include/flecs.h#L2120-L2213); [Manual, Deferred operations](https://github.com/SanderMertens/flecs/blob/v4.2.0/docs/Manual.md#L319-L330)). A stage has type `ecs_world_t*`, so APIs take "world or stage".

**Entity ids carry no world.** The low 32 bits are the index, the next 16 the generation, and the top 8 are id flags ([api_defines.h L331-333](https://github.com/SanderMertens/flecs/blob/v4.2.0/include/flecs/private/api_defines.h#L331-L333)). The explorer's REST server is a world singleton (`ecs_singleton_set(world, EcsRest, {0})`, default port 27750), so each world gets its own endpoint ([FlecsRemoteApi.md L26-29](https://github.com/SanderMertens/flecs/blob/v4.2.0/docs/FlecsRemoteApi.md#L26-L29)).

**For luna.** Take the shape: one import per World, module instance state stored in the World, time and pipeline per World. luna already has this pattern in singleton entities per module and `FixedTime` on `luna.core`. The lesson about component ids is the important one. luna registers components by descriptor name at run time, so ids differ between Worlds. Module code must never keep a component id, symbol or channel id in a static. It must look them up per World, through the World or through `ModuleCache<T>`, which is already keyed by `World::id()`. That is Flecs' `FLECS_MULTI_WORLD` table, built the other way round. Do not copy "same registration order in every World" as a rule: a replay World restored from a snapshot gets the snapshot's ids, and a fresh World gets whatever its modules register. Stages are irrelevant here, because luna's schedule is sequential.

---

## 2. Bevy (v0.20.1, released 2026-10-28)

**`WorldId` is per `World`, unique across time, and not part of `Entity`.** `WorldId(usize)` comes from a global atomic counter. Ids "created from this method are unique across time - if a given WorldId is Dropped its value still cannot be reused" ([identifier.rs L10-50](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_ecs/src/world/identifier.rs#L10-L50)). `Entity` is `{ index: EntityIndex(NonMaxU32), generation: EntityGeneration(u32) }`, repr'd as one `u64` ([entity/mod.rs L151, L252, L424-432](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_ecs/src/entity/mod.rs#L424-L432)), documented as "Unique identifier for an entity in a World" ([L337](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_ecs/src/entity/mod.rs#L337)).

**Guards sit on cached state, not on entities.** `QueryState::validate_world` panics with "Encountered a mismatched World. This QueryState was created from …", and the unsafe query methods say a mismatched `WorldId` "is unsound" ([query/state.rs L620-640](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_ecs/src/query/state.rs#L620-L640)). `SystemState` has the same check ([function_system.rs L405-420](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_ecs/src/system/function_system.rs#L405-L420)). An `Entity` used in the wrong World is not detected. For data that crosses Worlds, `MapEntities` exists because "entity IDs are valid only for the World they're sourced from, using Entity as references in components copied from another world will be invalid" ([map_entities.rs L22-33](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_ecs/src/entity/map_entities.rs#L22-L33)).

**SubApps.** A `SubApp` is "a secondary application with its own World". It has its own `plugin_registry`, its own `update_schedule` and an optional `extract` function that "gives mutable access to two app worlds" ([sub_app.rs L20-82](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_app/src/sub_app.rs#L20-L82)). Plugins are added per sub-app with `SubApp::add_plugins` ([L403](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_app/src/sub_app.rs#L403)). `App::insert_sub_app` and `remove_sub_app` exist ([app.rs L1235-1245](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_app/src/app.rs#L1235-L1245)). The order is fixed. `SubApps::update` runs the main schedule, then, for each other sub-app, `extract(&mut main.world)` followed by `update()`, then `clear_trackers` on the main world ([sub_app.rs L565-593](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_app/src/sub_app.rs#L565-L593)).

**The render world and extraction.** In 0.20, extraction lives in `bevy_extract`. `extract()` temporarily moves the main world into the sub world as the `MainWorld` resource, swapping in a scratch world so no allocation happens, runs `ExtractSchedule`, and moves it back ([extract_plugin.rs L99-150](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_extract/src/extract_plugin.rs#L99-L150)). `Extract<P>` "requires that the contained SystemParam does not mutate the world, as it uses a read-only reference to MainWorld" ([extract_param.rs L9-25](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_extract/src/extract_param.rs#L9-L25)). Entities are linked across the two worlds by `SubEntity` (on the main entity) and `MainEntity` (on the sub entity), kept by `SyncWorldPlugin`, which "maintains an entity-to-entity mapping between the main world and the sub world" ([sync_world.rs L1-60](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_extract/src/sync_world.rs#L1-L60)).

**Pipelined rendering.** The render sub-app is sent to a render thread. Sync and extract run on the main thread. Then the render schedule runs in parallel with the next main schedule, and "once both … are finished running, extract is run again" ([pipelined_rendering.rs L115-137](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_render/src/pipelined_rendering.rs#L115-L137)).

**Shared services.** `AssetServer` "can be cloned. It is backed by an Arc so clones will share state" ([server/mod.rs L61](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_asset/src/server/mod.rs#L61)). The render plugin inserts a clone of the main world's `AssetServer` into the render sub-app ([bevy_render lib.rs L427-435](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_render/src/lib.rs#L427-L435)). `Assets<T>` itself is a per-World resource ([assets.rs L276-287](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_asset/src/assets.rs#L276-L287)). The remote protocol (BRP) keeps one method table "for the main app" and one "for the render subapp". A client addresses a World by which method it calls, not by a world parameter ([bevy_remote lib.rs L573-605, L856-880](https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_remote/src/lib.rs#L573-L605)).

**What Bevy itself says is missing.** Open issue [#18884 "First-class multi-world support"](https://github.com/bevyengine/bevy/issues/18884) (2025): sub-apps "run one by one after the main app finished ticking". You cannot run a game world mid-frame between input and rendering. Extraction is main→sub only. The author wants a separate game world so that game saves do not mix with engine data and game systems cannot run on the wrong clock. [#16559 "Add an API to clone worlds"](https://github.com/bevyengine/bevy/issues/16559) asks for cloning with identical entity ids, for simulations that fork state, and is still open. See also [#16933](https://github.com/bevyengine/bevy/issues/16933) (systems over several worlds).

**For luna.** Take: `World::id()` unique across time. luna already has it (`NEXT_WORLD_ID` in `crates/luna-ecs/src/world.rs`, kept across `restore`). Also take a debug check where cached per-World state is used. `ModuleCache<T>` already finds state by `World::id()`, so the check comes almost free. Take the explicit link components for the rare cross-World link. Do not take: the render sub-world (luna rejected a second render ECS world) or the fixed main-then-subs order. #18884 is the warning. luna's Worlds need an App-level frame order chosen per World. For example: platform input, then the live World's steps, then the replay World's steps, then render extraction from the World or Worlds being shown. #16559 is exactly the replay need. luna can already restore a snapshot into a fresh World with the same ids, which Bevy cannot do.

---

## 3. Unity Entities (1.3) and Netcode for Entities (1.3)

**Worlds.** "Multiple Worlds may exist concurrently in the same application, but they are isolated from each other". `World.All` lists "all Worlds that currently exist", `World.DefaultGameObjectInjectionWorld` is the "Reference to the default World", and each World has `Name`, `Flags`, `Time` ("The world's simulated time"), `SetTime`/`PushTime`, `Update()` ("Update the World's default system groups") and `Dispose` ([World API](https://docs.unity3d.com/Packages/com.unity.entities@1.3/api/Unity.Entities.World.html)). "An entity's ID number is only unique within its own world" ([Worlds concepts](https://docs.unity3d.com/Packages/com.unity.entities@1.3/manual/concepts-worlds.html)). `Entity` has only `Index` and `Version` ([Entity API](https://docs.unity3d.com/Packages/com.unity.entities@1.3/api/Unity.Entities.Entity.html)).

**Bootstrap and systems per World.** "By default, when you enter Play mode, Unity creates a World instance and adds every system to this default world". A single `ICustomBootstrap` class takes over, and then your code inserts the updates of your worlds into the player loop ([Worlds concepts](https://docs.unity3d.com/Packages/com.unity.entities@1.3/manual/concepts-worlds.html)). `DefaultWorldInitialization.Initialize` "Initializes the default world or runs ICustomBootstrap if one is available". `GetAllSystems(WorldSystemFilterFlags, …)` filters system types, and `AddSystemsToRootLevelSystemGroups` injects them into the root groups of a given World ([DefaultWorldInitialization](https://docs.unity3d.com/Packages/com.unity.entities@1.3/api/Unity.Entities.DefaultWorldInitialization.html)). `World.CreateSystem<T>` creates "an instance of a system of type T in this World", so each World has its own system instances ([World API](https://docs.unity3d.com/Packages/com.unity.entities@1.3/api/Unity.Entities.World.html)). The root groups map to player-loop phases: Initialization, Update and PreLateUpdate ([System update order](https://docs.unity3d.com/Packages/com.unity.entities@1.3/manual/systems-update-order.html)).

**World kinds.** `WorldFlags`: `Live`, `Editor` ("Main Live World running in the Editor"), `Game`, `GameClient`, `GameServer`, `GameThinClient`, `Simulation` (background Live Worlds such as physics, AI, networking), `Shadow` ("World representing a previous state of another World typically to compute a diff"), `Staging`, `Streaming` and `Conversion` ([WorldFlags](https://docs.unity3d.com/Packages/com.unity.entities@1.3/api/Unity.Entities.WorldFlags.html)). `WorldSystemFilterFlags` (`LocalSimulation`, `ClientSimulation`, `ServerSimulation`, `ThinClientSimulation`, `Presentation`, `Editor`, `Streaming`, `BakingSystem`, …) say which kinds of World a system is created in ([WorldSystemFilterFlags](https://docs.unity3d.com/Packages/com.unity.entities@1.3/api/Unity.Entities.WorldSystemFilterFlags.html)).

**Moving data between Worlds.** `EntityManager.MoveEntitiesFrom` "allows you to transfer entities from one World to another", optionally filtered by a query and remapped through `EntityRemapInfo`. It throws "if the EntityQuery object used as the filter comes from a different world than the srcEntities EntityManager", and every overload "creates a sync point" ([MoveEntitiesFrom](https://docs.unity3d.com/Packages/com.unity.entities@1.3/api/Unity.Entities.EntityManager.MoveEntitiesFrom.html)). This is the streaming/staging pattern: load into a side World, then move the entities into the live World.

**Tools.** The Entities Hierarchy window lists the entities of each world, and "To select the Worlds in your project, use the drop-down in the top left of the window" ([Hierarchy window](https://docs.unity3d.com/Packages/com.unity.entities@1.3/manual/editor-hierarchy-window.html)).

**Netcode: several Worlds in one process.** `ClientServerBootstrap` calls `CreateDefaultClientServerWorlds()`. Further Worlds come from `CreateClientWorld()`, `CreateServerWorld()` and `CreateThinClientWorld()`, and the docs' stress test creates 10 thin clients. Systems are placed per World by group membership or by `[WorldSystemFilter(...)]`. The server runs a fixed tick (`SimulationTickRate`, default 60) and may run several ticks per frame. Clients run variable frames except for prediction ([Client and server worlds](https://docs.unity3d.com/Packages/com.unity.netcode@1.3/manual/client-server-worlds.html)). Prediction runs in `PredictedSimulationSystemGroup`. When a snapshot arrives, "Only ghosts that received an update in the snapshot are rolled back, not the whole simulation". `GhostUpdateSystem` "restores the predicted ghosts' state using the backup of the last full tick", and the client replays its stored inputs up to the current tick. Partial ticks are rolled back to the last full tick ([Prediction](https://docs.unity3d.com/Packages/com.unity.netcode@1.3/manual/intro-to-prediction.html)). The older name `GhostPredictionSystemGroup` does not appear in the 1.3 docs.

**For luna.** Take: Worlds as plain objects the App can create, update and dispose, with a kind or flags value that modules can test. luna's version is a World role on `luna.core` (`live`, `replay`, `preview`, `editor`, …) that the module manifest can filter on, like `WorldSystemFilter`. Take the hierarchy-style World picker for the inspector and MCP. Take the bulk move with remap as a later capability, if streaming wants it. luna already has `snapshot_tree` plus remapped restore. Do not take the per-entity partial rollback from Netcode. luna restores the whole World from a snapshot (ADR 0019). The `Shadow` flag (a World holding a previous state for diffing) is a cheap use of multi-World that luna gets for free.

---

## 4. Unreal Engine (5.8.4-release)

**Worlds and contexts.** The engine keeps `TIndirectArray<FWorldContext> WorldList` ([Engine.h L3696](https://github.com/EpicGames/UnrealEngine/blob/5.8.4-release/Engine/Source/Runtime/Engine/Classes/Engine/Engine.h#L3696)). Each `FWorldContext` is "a track … another track of progression for worlds to live on". "For the GameEngine, there will be one WorldContext until we decide to support multiple simultaneous worlds. For the EditorEngine, there may be one WorldContext for the EditorWorld and one for the PIE World." Outside code "should not keep pointers" to contexts. It passes `UWorld*`, and the engine looks up the context ([Engine.h L328-349](https://github.com/EpicGames/UnrealEngine/blob/5.8.4-release/Engine/Source/Runtime/Engine/Classes/Engine/Engine.h#L328-L349)). A context holds `WorldType`, `ContextHandle`, `PIEInstance`, `PIEPrefix`, `OwningGameInstance`, `GameViewport`, its active net drivers, its own `AudioDeviceID` and an optional `PIEFixedTickSeconds` ([Engine.h L351-430](https://github.com/EpicGames/UnrealEngine/blob/5.8.4-release/Engine/Source/Runtime/Engine/Classes/Engine/Engine.h#L351-L430)). Lookup goes through `GetWorldContextFromWorld` / `GetWorldContextFromHandle` ([L3580-3608](https://github.com/EpicGames/UnrealEngine/blob/5.8.4-release/Engine/Source/Runtime/Engine/Classes/Engine/Engine.h#L3580-L3608)) and `GetWorldFromContextObject`, which "Obtain[s] a world object pointer from an object with has a world context" ([L2987-2994](https://github.com/EpicGames/UnrealEngine/blob/5.8.4-release/Engine/Source/Runtime/Engine/Classes/Engine/Engine.h#L2987-L2994)).

**World types.** `EWorldType`: `None`, `Game`, `Editor`, `PIE`, `EditorPreview`, `GamePreview`, `GameRPC` and `Inactive` ("An editor world that was loaded but not currently being edited") ([EngineTypes.h L1368-1396](https://github.com/EpicGames/UnrealEngine/blob/5.8.4-release/Engine/Source/Runtime/Engine/Classes/Engine/EngineTypes.h#L1368-L1396)).

**What a UWorld owns.** It owns its render scene (`FSceneInterface* Scene`), its physics scene (`FPhysScene* PhysicsScene`), `NavigationSystem`, `AISystem`, `TimerManager`, `TimeSeconds`/`DeltaTimeSeconds`, its `OwningGameInstance` and a `FWorldSubsystemCollection` ([World.h L1421-1588, L1755, L2010-2025, L4475](https://github.com/EpicGames/UnrealEngine/blob/5.8.4-release/Engine/Source/Runtime/Engine/Classes/Engine/World.h#L1421-L1588)).

**Several PIE instances in one process.** `RunUnderOneProcess`: "Spawn multiple player windows in a single instance of UE. This will load much faster, but has potential to have more issues" ([LevelEditorPlaySettings.h L388-390](https://github.com/EpicGames/UnrealEngine/blob/5.8.4-release/Engine/Source/Editor/UnrealEd/Classes/Settings/LevelEditorPlaySettings.h#L388-L390)). The game instance is "high-level manager object for an instance of the running game … Running in PIE (play-in-editor) will generate one of these per PIE instance" ([GameInstance.h L143-148](https://github.com/EpicGames/UnrealEngine/blob/5.8.4-release/Engine/Source/Runtime/Engine/Classes/Engine/GameInstance.h#L143-L148)).

**Subsystem lifetimes.** "Engine → UEngineSubsystem, Editor → UEditorSubsystem, GameInstance → UGameInstanceSubsystem, World → UWorldSubsystem, LocalPlayer → ULocalPlayerSubsystem" ([Engine API index](https://dev.epicgames.com/documentation/unreal-engine/API/Runtime/Engine); [Programming Subsystems](https://dev.epicgames.com/documentation/unreal-engine/programming-subsystems-in-unreal-engine)). A world subsystem decides per world type whether it exists. `DoesSupportWorldType`: "By default, world subsystems support game, PIE, and editor worlds but not preview worlds" ([WorldSubsystem.h L60-66](https://github.com/EpicGames/UnrealEngine/blob/5.8.4-release/Engine/Source/Runtime/Engine/Public/Subsystems/WorldSubsystem.h#L60-L66)).

**Replay.** "the Replay system works by using a DemoNetDriver to read data drawn from the built-in replication system". On playback, the driver "will have access to all of the replicated information that was available during live play … so that it can reconstruct the events of the game" ([Using the Replay System](https://dev.epicgames.com/documentation/unreal-engine/using-the-replay-system-in-unreal-engine)). Checkpoints are recorded every 30 s by default, and "Increasing the length of time between checkpoints will make scrubbing backward … slower" ([DemoNetDriver and Streamers](https://dev.epicgames.com/documentation/unreal-engine/demonetdriver-and-streamers-in-unreal-engine)). Scrubbing is `GotoTimeInSeconds`. It loads the nearest checkpoint and fast-forwards. Startup actors "need to be rolled back during scrubbing by being destroyed and re-spawned" ([DemoNetDriver.h L197-299, L378-383](https://github.com/EpicGames/UnrealEngine/blob/5.8.4-release/Engine/Source/Runtime/Engine/Classes/Engine/DemoNetDriver.h#L197-L299)).

**Kill cam beside the live game: duplicated level collections.** The Memory Streamer "is ideal for 'instant replay' features in sports titles or 'kill cams' in shooters". "The live game is able to continue, invisibly and silently, while the player is watching a replay". Levels fall into three collections ([DemoNetDriver and Streamers](https://dev.epicgames.com/documentation/unreal-engine/demonetdriver-and-streamers-in-unreal-engine)):

| Collection | Contents | During replay |
|---|---|---|
| `DynamicSourceLevels` | persistent level and gameplay sub-levels | hidden, still ticking and receiving network updates |
| `DynamicDuplicatedLevels` | copies of the source levels, made at load | shown; the replay plays here, then they are emptied |
| `StaticLevels` | static geometry, ambient sound and effects | shared by both, never duplicated "in order to save memory" |

The docs then say: "we can create one DemoNetDriver for the Dynamic Source Levels, and another for the Dynamic Duplicate Levels". In source, each `FLevelCollection` carries its own `GameState`, `NetDriver`, `DemoNetDriver` and visibility ([World.h L631-700](https://github.com/EpicGames/UnrealEngine/blob/5.8.4-release/Engine/Source/Runtime/Engine/Classes/Engine/World.h#L631-L700); [ELevelCollectionType, EngineTypes.h L4480-4505](https://github.com/EpicGames/UnrealEngine/blob/5.8.4-release/Engine/Source/Runtime/Engine/Classes/Engine/EngineTypes.h#L4480-L4505)). `UWorld::DuplicateRequestedLevels` creates the duplicate ([World.h L3652-3658](https://github.com/EpicGames/UnrealEngine/blob/5.8.4-release/Engine/Source/Runtime/Engine/Classes/Engine/World.h#L3652-L3658)). The engine hook to opt in is still named `Experimental_ShouldPreDuplicateMap`, because "it's not safe to copy the dynamic levels once they've been fully initialized, so we pre-duplicate them when the original levels are first created" ([Engine.h L3201-3207](https://github.com/EpicGames/UnrealEngine/blob/5.8.4-release/Engine/Source/Runtime/Engine/Classes/Engine/Engine.h#L3201-L3207)). Note that this is two *simulations inside one UWorld* (two level collections), not two UWorlds.

**For luna.** Take: the three lifetimes (App, World, and a per-World module instance), with modules able to opt out of World roles (`DoesSupportWorldType`). Take a per-World record held by the App, with role, focus, audio routing and owning input. Most of all, take the replay structure. Gameplay state is duplicated, static content is shared and not duplicated, the live simulation keeps stepping while hidden, and the replay has its own input source. luna can do this with two real Worlds, which Unreal could not. The cost Unreal avoided by not duplicating `StaticLevels` lands on luna's asset entities (Synthesis c). Do not take a world type list with editor-only entries baked into the core. luna's roles should be data that modules read.

---

## 5. Godot 4 (stable)

**A world is a partition of the servers, not an object store.** `World3D` is the "Class that has everything pertaining to a world: A physics space, a visual scenario, and a sound space". Its properties are `space` ("The World3D's physics space"), `scenario` ("visual scenario"), `navigation_map` ("The RID of this world's navigation map"), `environment` and `direct_space_state` ([World3D](https://docs.godotengine.org/en/stable/classes/class_world3d.html)).

**Per viewport, shareable.** "For 3D, a Viewport will contain a World3D … By default, newly created Viewports do not contain a World3D but use the same as their parent Viewport. The Root Viewport always contains a World3D." Setting a World3D on a Viewport "will separate all children nodes of this Viewport" and "prevent them from interacting with the parent Viewport's World3D". "For 2D, each Viewport always contains its own World2D", and sharing one is done by setting `world_2d` in code ([Using Viewports](https://docs.godotengine.org/en/stable/tutorials/rendering/viewports.html)). `own_world_3d`: "the viewport will use a unique copy of the World3D". `find_world_3d()` searches the viewport and its ancestors ([Viewport](https://docs.godotengine.org/en/stable/classes/class_viewport.html)).

**Servers are shared, and each holds one space or scenario per world.** "A space is a self-contained world for a physics simulation. It contains bodies, areas, and joints" ([PhysicsServer3D](https://docs.godotengine.org/en/stable/classes/class_physicsserver3d.html)). "In 3D, all visual objects must be associated with a scenario … The scenario is a visual representation of the world", and an instance is attached with `instance_set_scenario` ([RenderingServer](https://docs.godotengine.org/en/stable/classes/class_renderingserver.html)). NavigationServer3D "handles navigation maps, regions and agents" ([NavigationServer3D](https://docs.godotengine.org/en/stable/classes/class_navigationserver3d.html)).

**Object ids are process-wide.** `get_instance_id()` "Returns the object's unique instance ID", usable with `instance_from_id()`, and "only useful during the current session" ([Object](https://docs.godotengine.org/en/stable/classes/class_object.html)). Nodes in different worlds share one id space, so a node reference never names the wrong world. **Resources are shared.** "When the engine loads a resource from disk, it only loads it once", and "images, meshes, etc. are all shared between the scene instances" ([Resources](https://docs.godotengine.org/en/stable/tutorials/scripting/resources.html)).

**For luna.** Godot's World3D is what an ECS World is *not*: there is one scene tree and one object space, partitioned only for physics, rendering and navigation. The part to take is the server side. luna's renderer, physics module and navigation keep one scene, space or map per ECS World, keyed by `World::id()`. The same Jolt-backed module can hold several side worlds (ADR 0018's "side world" is a module cache, so there is one per ECS World). A viewport or camera shows exactly one World, and two viewports can show two Worlds, which is how a kill cam overlay or picture-in-picture replay is drawn. Do not take the shared object space: luna's Worlds are isolated by design.

---

## 6. Overwatch (GDC 2017)

Sources: Timothy Ford, "'Overwatch' Gameplay Architecture and Netcode" ([GDC Vault](https://gdcvault.com/play/1024001/Overwatch-Gameplay-Architecture-and); [official GDC upload](https://www.youtube.com/watch?v=W3aieHjyNvw)). Philip Orwig, "Replay Technology in 'Overwatch': Kill Cam, Gameplay, and Highlights" ([GDC Vault](https://www.gdcvault.com/play/1024053/Replay-Technology-in-Overwatch-Kill)). Ford's content below comes from the video's auto-captions, at the timestamps given. Orwig's talk could not be watched (no public recording found), so only its abstract is cited.

**The ECS.** "the world is something we call the entity admin": it stores an array of systems and a hash map of entities keyed by a 32-bit entity id ([4:01](https://www.youtube.com/watch?v=W3aieHjyNvw&t=241s)).

**The kill cam is a second world.** "killcam we're gonna have two different … simulation environments one the live games one the kill[cam]". "you add a second pristine ECS world one for the live game and one for the replay". "the server is going to send down a big fat network stream of 8 to 12 seconds then we're gonna spin up … the replay admin and give it that network stream as if it came off the wire". "all those systems all those components all those behaviors don't know that they're not being predicted on that client" ([11:07-11:54](https://www.youtube.com/watch?v=W3aieHjyNvw&t=667s)). So the recorded data is the server's network stream (replicated state), not raw inputs, and it is replayed through the normal client systems.

**What broke: global access.** "all these call sites where we had these globally accessed systems were suddenly wrong there wasn't a single global entity admin anymore". The fix was singleton components: "components that live on an anonymous single entity and are usually accessed directly through the entity admin". "we moved most of the state that was in systems into these singletons" ([12:02-12:41](https://www.youtube.com/watch?v=W3aieHjyNvw&t=722s)).

**Determinism and rollback.** Movement keeps a ring buffer of movement states and a ring buffer of inputs. On a misprediction, the client restores the authoritative movement state and "replay[s] all of our inputs to catch back up" ([27:54-28:37](https://www.youtube.com/watch?v=W3aieHjyNvw&t=1674s)). Abilities (Statescript) "can scrub back and forth through time" and follow "the same roll back and roll forth principle" ([33:14-34:01](https://www.youtube.com/watch?v=W3aieHjyNvw&t=1994s)).

**Orwig's talk** promises "How and why Blizzard refactored their game client architecture to support an interruptible kill cam" and "How to generate and transfer reels within a hard respawn deadline" ([GDC Vault abstract](https://www.gdcvault.com/play/1024053/Replay-Technology-in-Overwatch-Kill)). *Not verified:* how the reel is recorded on the server, how the live world keeps running during the kill cam, and how interruption works. These are in Orwig's talk, which was not available.

**For luna.** This is the closest match to luna's plan, and luna is already where Overwatch ended up. Module state lives in singleton entities per module, and caches are found per World through `ModuleCache<T>`, not through globals. The audit for #207 is the same one Overwatch had to do: find every static, `thread_local`, `OnceLock` or global in modules and in the module host that assumes one World. Take the "replay World doesn't know it is a replay" property. The systems run unchanged, and only the input source differs. Overwatch's input source is replicated state, while luna's is the recorded `StepInput` plus a starting snapshot, which is smaller and needs determinism (ADR 0019).

---

## 7. Photon Quantum (3.x)

**The frame is the game state.** "All the game state is stored in the Frame, which is passed into the Update() function". "game clients only exchange player input with the simulation running locally on all clients" ([Quantum intro](https://doc.photonengine.com/quantum/current/quantum-intro)).

**Predicted and verified frames.** "A verified frame is guaranteed to be deterministic and identical on all client simulations". It advances only with server-confirmed input. "Predicted frames do not require server-confirmed input". "Quantum always rolls-back and re-simulates frames". Before predicting, the predicted frame copies component data from the verified frame (`SimulationConfig.Entities.CopyMode`: `Full` copies all blocks, `Diff` only blocks written since the last copy) ([Frames](https://doc.photonengine.com/quantum/current/manual/frames)). `Frame.IsVerified` lets code act only on verified frames ([Frames](https://doc.photonengine.com/quantum/current/manual/frames)). The simplified loop is: collect input, predict, receive verified input, roll back to the last verified frame, re-run to the present ([Prediction culling tutorial](https://doc.photonengine.com/quantum/v3/video-tutorials/prediction-culling)).

**Replays.** "Running a Quantum replay requires four parts": the same application build (game and Quantum libraries), the game assets (asset database), the session configs (`SimulationConfig`, `RuntimeConfig`) and the input history. `QuantumReplayFile` holds the delta-compressed input history, the configs, `InitialTick` plus optional `InitialFrameData` ("used for save games"), optional `Checksums` ("omit for production") and an optional serialized asset database. Recording is switched on with `RecordingFlags.Input | Checksums`. Playback creates a session in `DeterministicGameMode.Replay` with a replay input provider and can verify checksums as it runs ([Replay](https://doc.photonengine.com/quantum/current/manual/replay)).

**Instant replay beside the live game.** Instant replays, "like kill-cam replays which happen during the game", run "in an auxiliary QuantumRunner, and then gets back to the default runner once the instant replay is over" ([Replay](https://doc.photonengine.com/quantum/current/manual/replay)). The live runner keeps snapshots for this. `InstantReplaySettings` has `SnapshotsPerSecond` and `LengthSeconds`, with a default of "3 seconds and 1 snapshot per second" ([InstantReplaySettings API](https://doc-api.photonengine.com/en/quantum/current/struct_quantum_1_1_instant_replay_settings.html); this page blocks automated fetching, so the values were read from its search index entry).

**Assets are outside the state.** "Asset data is not considered part of the game state and is therefore not rolled back". Switching an `asset_ref` is rollback-safe, but writing into an asset is "not deterministic" ([Assets in simulation](https://doc.photonengine.com/quantum/current/manual/assets/assets-simulation)).

**For luna.** This maps almost one to one onto luna's primitives:

| Quantum | luna |
|---|---|
| Frame (whole game state) | World snapshot (ADR 0019) |
| Verified frame | snapshot taken after a step whose `StepInput` is confirmed |
| Predicted frame copied from verified | restore the snapshot into the same World and re-step |
| Auxiliary runner for instant replay | a replay World created from a snapshot in the live World's ring |
| Input history + configs + build + asset DB | `StepInput` log + module set and versions + asset content |
| Checksums per tick | a hash of the snapshot bytes per step (opt-in) |
| Assets outside the frame, immutable | **differs**: luna's assets are entities with blobs inside the snapshot |

Take: periodic snapshots kept in a ring for instant replay, replay as a World in a "replay" role whose only input is the recording, checksums as an opt-in development aid, and the rule that a replay names its module versions and asset content. The last row is the gap. A ring of luna snapshots copies every mesh and texture blob each time unless asset bytes are shared or excluded (Synthesis c).

---

## 8. Smaller ECS libraries (optional)

- **EnTT v4.0.0.** The default entity is 20-bit index + 12-bit version ([entity.hpp L44-45](https://github.com/skypjack/entt/blob/v4.0.0/src/entt/entity/entity.hpp#L44-L45)). Several `entt::registry` objects are independent. The handle that knows its registry is a separate type, `basic_handle`, a "Tiny wrapper around a registry and an entity" ([handle.hpp L82-88](https://github.com/skypjack/entt/blob/v4.0.0/src/entt/entity/handle.hpp#L82-L88)). So the id stays thin, and the world travels beside it when needed.
- **Arch v2.1.0.** Without `PURE_ECS`, `Entity` is `{ Id, WorldId, Version }` ([Entity.cs L145-160](https://github.com/genaray/Arch/blob/v2.1.0/src/Arch/Core/Entity.cs#L145-L160)), and extension methods find the world with `World.Worlds[entity.WorldId]` ([EntityExtensions.cs L25](https://github.com/genaray/Arch/blob/v2.1.0/src/Arch/Core/Extensions/EntityExtensions.cs#L25)). `World.Create` reuses ids from `RecycledWorldIds` ([World.cs L103-125](https://github.com/genaray/Arch/blob/v2.1.0/src/Arch/Core/World.cs#L103-L125)). The world id has no generation, so an entity from a disposed world resolves into whatever world took its slot.
- **DefaultEcs 0.17.2.** `Entity` holds `short Version`, `short WorldId` and `int EntityId`, and resolves through `World.Worlds[WorldId]` ([Entity.cs L23-46](https://github.com/Doraku/DefaultEcs/blob/0.17.2/source/DefaultEcs/Entity.cs#L23-L46)).

**For luna.** These are the only designs found with a world in the id, and both do it for C# convenience. Arch's id reuse shows the hazard. An embedded world id is only safe if world ids are never reused, and luna's 53-bit budget has no room for a non-reused one.

---

## 9. What luna has today, and what #207 must change

| Today | Multi-World status |
|---|---|
| `World::id()` from a global counter, never reused, kept by `restore` (`crates/luna-ecs/src/world.rs`) | ready; same as Bevy's `WorldId` |
| `ModuleCache<T>` statics keyed by `World::id()`, weak refs (`crates/luna-app/src/cache.rs`) | ready for per-World module caches, like Flecs' per-world id table |
| `App { world: World, schedule, modules, capabilities, apis, docs, requests }` (`crates/luna-app/src/app.rs`) | **changes**: `world`, `schedule`, the module instances and the invoke cursor become per World; capabilities, API tables, docs and the module *library* registry stay App-wide |
| Module singletons and `FixedTime` on `luna.core` | ready; time and fixed step are already World data |
| Snapshot = descriptors + symbols + singletons + allocator + rows + blobs; `restore` keeps entity and symbol ids and matches components by name (`crates/luna-ecs/src/snapshot.rs`) | ready to seed a replay World with identical ids |
| Assets are entities with `Box<[u8]>` blobs in the World | **pressure**: copied per World and per snapshot (Synthesis c) |
| Renderer extracts from *the* World by change logs | **changes**: extract from each shown World; GPU caches keyed per World, or by asset content where assets are shared |
| MCP: four static tools, capabilities at the invoke boundary, `script.eval` on `luna.world` | **changes**: a `world` argument (default: focused World), `world.list`/`world.create`/`world.remove` capabilities (`remove` is the existing verb) |

Nothing here forces a change to `Entity`, to the core ECS, or to the snapshot as the save/rollback/replay primitive. The forced changes are in the App (one App, many Worlds, each with a module set and a schedule) and possibly in how asset bytes are stored.

---

## 10. Synthesis

### (a) World ids and entity handles

| Engine | Entity layout | World in id? | Guard / cross-world tool |
|---|---|---|---|
| Flecs | 32 index + 16 gen + 8 flag bits | no | per-world C++ component id table; REST per world |
| Bevy | 32 index + 32 gen | no | `WorldId` check on `QueryState`/`SystemState`; `MapEntities`; `MainEntity`/`SubEntity` |
| Unity Entities | `Index` + `Version` | no | `MoveEntitiesFrom` with `EntityRemapInfo`; query-from-other-world throws |
| Unreal | `UObject*` | implicit via the object's outer chain | `GetWorldFromContextObject`; contexts own worlds |
| Godot | process-wide `ObjectID` | n/a (one object space) | none needed |
| Quantum | `EntityRef` (index + version) | no | frames are copies of one game; ids agree across frames |
| EnTT | 20 + 12 bits | no | `basic_handle` = registry pointer + entity |
| Arch, DefaultEcs | id + version + world index | **yes** | world index used to find the world; Arch reuses world indices |

luna should keep `Entity` world-free, for three reasons. First, the 53-bit JSON-exact budget is spent. Second, a replay World restored from a live snapshot must have the *same* ids, so "the same entity in two Worlds" is a feature (Quantum's frames, Bevy #16559). Third, every engine that scales keeps the world in the context, not in the id. Rules that follow:

- **Context names the World.** Every Rust/C/script call already has a `&World`. Every MCP call names a World or uses the focused one. A script runs against one `luna.world`.
- **No cross-World entity references in components.** A link between Worlds is an explicit pair, for example a component holding `(world_id: u64, entity)` read only by the App or a module that owns the link. That is the `MainEntity`/`SubEntity` pattern, with the World named.
- **Debug guard.** Per-World cached state (a module's prepared queries, `ModuleCache<T>` slots) asserts the World id it was built for, as Bevy's `validate_world` does.

### (b) Per-World vs shared services

| Service | Flecs | Bevy | Unity | Unreal | Godot | Quantum | luna (proposed) |
|---|---|---|---|---|---|---|---|
| Entities, components, symbols | world | World | World | UWorld (levels) | shared object space | frame | **World** |
| Systems / schedule | world pipeline | SubApp schedules | World systems | world tick + `UWorldSubsystem` | one SceneTree | runner | **World** |
| Time, fixed step | `ecs_world_info_t` | per-World `Time` | `World.Time` | `UWorld::TimeSeconds` | — | session | **World** (`FixedTime` singleton) |
| Module/plugin instances | imported per world | plugins per SubApp | systems per World by filter | world subsystems | — | — | **World** (manifest may filter by role) |
| Physics | — | — | — | `FPhysScene` per UWorld | space per World3D | in frame | **per World** (module side world per World) |
| Render scene | — | render World (SubApp) | presentation World | `FSceneInterface` per UWorld | scenario per World3D | Unity view | **per World**, in the shared renderer |
| Navigation | — | — | — | per UWorld | map per World3D | — | **per World** |
| Renderer / device / window | — | shared | shared | engine | `RenderingServer` | Unity | **App** |
| Asset loading and bytes | — | `AssetServer` Arc-shared | — (not verified) | engine (UObject packages) | loaded once per process | asset DB, immutable | **App** (see c) |
| Audio device | — | — | — | `AudioDeviceID` per context | — | — | **App**; focus picks which World is heard |
| Tools / inspector | REST per world | BRP per main/render | world drop-down | world contexts | — | — | **App**, with a World argument |
| Script host | — | — | — | — | — | — | **App** (one V8/QuickJS host); a script module evaluated once per App and installed per World (decided by the human, #206) |
| MCP agent link | — | — | — | — | — | — | **App** |

### (c) Assets across Worlds

Every engine studied shares asset data across worlds: Bevy's `Arc` `AssetServer`, Godot's load-once resources, Quantum's immutable asset database outside the frame, Unreal's packages, plus `StaticLevels` that replay does not duplicate. None of them stores asset bytes inside the world's own state. luna does (ADR 0021: assets are entities with blobs). With several Worlds, that means:

1. A second World that loads the same scene loads its own copy of every mesh and texture blob.
2. A snapshot of a World contains its asset blobs, so a ring of instant-replay snapshots copies them N times.
3. The renderer's GPU caches, keyed by `(World, Entity)`, upload the same mesh twice.

Options, from least to most change:

- **Share blob bytes.** Blobs become immutable, reference-counted bytes (`Arc<[u8]>` instead of `Box<[u8]>`), so cloning a World or restoring a snapshot in memory shares them. The renderer keys GPU resources by blob identity or content hash, not by `(World, Entity)`. Assets stay entities, and the model is unchanged.
- **Snapshots that skip asset entities.** A snapshot flag (like `TRANSIENT`) leaves out entities marked as loaded assets. On restore, they are resolved by `AssetId` from the App's asset database. This is Unreal's `StaticLevels` split, applied to snapshots. A replay or save then names asset content by id and version, as Quantum's replay file names its asset database.
- **An App-wide asset World.** Asset entities live in one shared World, and gameplay Worlds reference them. This breaks "Entity is the only handle" across Worlds, and it is what (a) argues against.

The first two together keep ADR 0021 and give replay what it needs. The third does not. This is the one point where #206 forces a decision on the existing model. #207 should record it.

### (d) What replay needs from the multi-World mechanism

| Need | Evidence | Mechanism requirement |
|---|---|---|
| A second simulation beside the live one | Overwatch "second pristine ECS world"; Unreal duplicated collection with its own `DemoNetDriver`; Quantum auxiliary runner | create a World at run time, install the same modules, destroy it after |
| Seeded from recent state | Quantum `InstantReplaySettings` (3 s, 1/s); Unreal checkpoints (30 s) + fast-forward | create a World *from a snapshot*, keeping ids; keep a ring of snapshots of the live World |
| Fed recorded data as if live | Overwatch network stream "as if it came off the wire"; Quantum `DeterministicGameMode.Replay` + input provider | per-World input source: the live World reads platform input, the replay World reads a `StepInput` log |
| Runs at its own pace | Unreal fast-forward on scrub; Netcode multiple ticks per frame | per-World step budget (0, 1 or many fixed steps per App frame), independent of the live World |
| Live World keeps going, hidden | Unreal hides source levels but keeps ticking; Overwatch "interruptible kill cam" | render and audio *focus* is App state that points at a World; an unfocused World still steps |
| Same code and data | Quantum: same build, asset DB, configs | the replay names module names and versions and asset content; refuse or warn on mismatch |
| Divergence detection | Quantum checksums | opt-in per-step hash of the World snapshot (or of non-asset rows) |
| No side effects leak | Quantum replay mode; Unreal separate net driver | World role on `luna.core`; modules with outside effects (network, save files, achievements, agent writes) skip or redirect in `replay` role; presentation intents (ADR 0019) still play |
| Static content not duplicated | Unreal `StaticLevels` | shared asset bytes (option 1 in c) |
| Scrubbing | Unreal `GotoTimeInSeconds` = nearest checkpoint + fast-forward | restore nearest snapshot into the replay World, then step N times; needs snapshots + input log indexed by step |

Overwatch's kill cam and Unreal's replays feed recorded replicated state. Quantum feeds recorded input. Determinism (ADR 0019) lets luna take Quantum's route, which records far less.

### (e) Routing tools, editor and inspector to a World

| Engine | How a tool picks its world |
|---|---|
| Unreal | `FWorldContext` per world (editor, each PIE instance); outside code passes a `UWorld*` or a world context object, and the engine resolves the context |
| Unity | Entities Hierarchy has a world drop-down; systems pick Worlds by `WorldSystemFilter` |
| Flecs | the REST server is a singleton (`EcsRest`) of the world that sets it, so each world that sets one serves itself |
| Bevy | no world parameter; BRP methods are registered for the main app or the render sub-app |
| Godot | — (not researched beyond viewports) |

For luna: the agent link and the inspector are App services. Each MCP request may carry `world` (an id from `world.list`, or a role name such as `live`). Without it, the request goes to the App's focused World. Capabilities run at that World's invoke boundary, between its steps. `script.eval` gets the chosen World as `luna.world`. Like Unity's drop-down, the inspector UI shows the World list and the current choice. Unlike Bevy, the World is a parameter, not a property of the verb, so the same verbs work on live, replay and preview Worlds.
