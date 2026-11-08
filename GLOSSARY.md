# luna-engine

A Rust game engine for native (Vulkan) and the browser (WebGPU), built on an archetype ECS, modular and hot-pluggable, operable by agents through MCP.

## ECS

**World**:
The container of all entities, components, resources and the schedule of one running game.
_Avoid_: Scene, registry

**Entity**:
A 64-bit id (index + generation) naming a row of components in the World.
_Avoid_: Object, actor, handle

**Component**:
A named POD value type with a layout descriptor, stored per entity.
_Avoid_: Property, attribute

**Component Descriptor**:
The name, size, alignment and field list that describe a Component's layout to Rust, C, hot modules and scripts.
_Avoid_: Type info, schema

**Table**:
The storage for all entities that have exactly the same set of Components, one column per Component.
_Avoid_: Archetype (when meaning the storage), chunk

**Chunk**:
A contiguous range of rows of one Table handed to a single task during iteration.
_Avoid_: Batch, block

**System**:
A function run by the Schedule with exclusive access to the World.

**Resource**:
A singleton value owned by the World rather than by an Entity.

**Blob**:
Variable-size bytes an Entity holds under a registered name beside its Components, freed with the Entity.
_Avoid_: Blob handle, buffer, attachment

**Event Channel**:
A named, bounded, ordered log of POD event records in the World, read with cursors.
_Avoid_: Signal, message queue, observer

**Event Cursor**:
A reader's position in an Event Channel; reading returns the records after it, or reports that the reader missed some.

## Modules

**Module**:
A unit of engine functionality with a manifest, dependencies and a lifecycle; it registers Components, Systems and Capabilities and owns them.
_Avoid_: Subsystem, feature, plugin (for a single unit)

**Plugin**:
A named set of Modules that is enabled or disabled together.
_Avoid_: Package, bundle

**Static Module**:
A Module compiled into the engine binary; it can be disabled and re-enabled while running.

**Hot Module**:
A Module loaded from a file at runtime (native dynamic library or wasm) through the Host API; it can be loaded, unloaded and reloaded while running.
_Avoid_: DLL plugin, mod

**Host API**:
The versioned C function table through which a Hot Module reaches the engine.

## Agent access

**Capability**:
A named, schema-described operation a Module exposes to agents, invoked with JSON arguments.
_Avoid_: Tool (reserved for the four MCP tools), command, endpoint

**Capability Catalog**:
The set of Capabilities currently registered by enabled Modules.

**MCP Bridge**:
The native process that speaks MCP to the agent and forwards Capability invocations to a running engine.

**Engine Link**:
The WebSocket connection a running engine opens to the MCP Bridge; the Bridge fetches the Capability Catalog and invokes Capabilities over it.

## Rendering

**RHI**:
The engine's graphics API over the Vulkan and WebGPU backends.

**Backend**:
One implementation of the RHI (null, WebGPU, Vulkan) behind the `Backend` trait.
_Avoid_: Driver, API (for an implementation)

**Handle**:
A Copy 64-bit id (slot index + generation) naming a GPU object owned by the Backend.
_Avoid_: Resource id, pointer

**Command List**:
The recorded, backend-agnostic sequence of GPU commands handed to the Backend at submit.
_Avoid_: Command buffer (the backend-native object)

**Capabilities**:
The features and limits a device negotiated with its adapter, which upper layers branch on.
_Avoid_: Caps (in prose), feature set

**Render Graph**:
A per-frame description of passes and the resources they read and write, from which order and synchronization are derived.

**Pass**:
One node of the Render Graph: a render, compute or transfer step that declares its resource accesses and records commands.
_Avoid_: Node, job

**Transient Resource**:
A buffer or texture the Render Graph allocates for one frame from a pool; its contents start undefined.

**Imported Resource**:
A buffer or texture that outlives the frame (swapchain image, GPU scene buffers), handed to the Render Graph with its initial and final states.
_Avoid_: External resource, persistent resource

**Cluster**:
A small patch of up to 128 triangles, the unit of culling and LOD selection in virtual geometry.
_Avoid_: Meshlet (except when quoting other engines)

**Cluster Group**:
A set of adjacent Clusters simplified together to produce the next coarser LOD level.

**Visibility Buffer**:
A screen-sized 32-bit target holding the visible cluster and triangle per pixel, resolved into material data later.

**Dynamic Mesh**:
A triangle mesh whose vertices change every frame (a soft body), handed to the renderer through `RenderDynamicMeshes` and drawn into the G-buffer with the cluster geometry.

## Physics

**Body**:
A simulated object of the physics world: shape, motion type (static, kinematic, dynamic), pose and velocities. An entity gets a rigid one through a `RigidBody` component; soft bodies, ragdoll parts and characters are bodies too, made by the `luna.physics` module for their own entities.
_Avoid_: Collider, actor

**Soft Body**:
A Body made of vertices held together by constraints (cloth, rope, pressurized volumes), simulated with XPBD.
_Avoid_: Deformable, cloth body

**Groom**:
The hair of one entity: guide strands simulated on the GPU by `luna.physics_hair` and the render strands that follow them.
_Avoid_: Hair system, hair asset

**Strand**:
One hair: a chain of vertices from a root on the scalp. The renderer draws strands as camera-facing ribbons straight from GPU buffers (`RenderStrands`).

**Fixed Step**:
One simulation advance of a constant duration (default 1/60 s); a frame runs as many as its time adds up to.
_Avoid_: Tick, physics frame

**Physics Snapshot**:
The physics state the `luna.physics` module leaves in the World when disabled, from which enabling it continues.

**Ragdoll**:
A body per skeleton joint, held together by constraints, that can be posed, follow an animation through kinematics or constraint motors, or go limp.
_Avoid_: Rig

**Saved State**:
What the simulation changes (poses, velocities, sleep timers, cached contacts, constraint impulses, gravity) recorded as bytes, so a world with the same bodies and constraints can roll back to it and repeat the run bit for bit. Settings, shapes and the set of bodies are not part of it.
_Avoid_: Savegame, checkpoint

## Platform

**Input Event**:
One thing the user did (a key, typed text, an IME composition step, a pointer, touch or gamepad change), in the order it happened; the frame's events sit next to the held state in `Input`.
_Avoid_: Message, signal

**Input Action**:
A named intent (`ui_accept`, `jump`) with bindings to keys, mouse buttons and gamepad inputs and a deadzone, pressed while any binding is held.
_Avoid_: Shortcut (when meaning the action), keybinding

**Binding**:
One input of an Input Action, written as text: `cmd+shift+z`, `code:KeyW`, `mouse:Left`, `pad:south`, `pad:left_x-`.

**Command Modifier**:
The shortcut modifier of the platform: Meta (Command) on Apple systems, Ctrl elsewhere.
_Avoid_: Cmd-or-Ctrl

**Platform Services**:
What the OS or browser offers a UI beyond the window: clipboard (text and pictures), cursor shape and per-shape pictures, IME with surrounding text, virtual keyboard, opening URIs, dropped files, plus a queue for injected input. Headless they live in memory.
_Avoid_: Display server

**Preedit**:
The text an IME is still composing, drawn at the caret until it is committed or cancelled.
_Avoid_: Composition string, marked text

**Text Bridge**:
The hidden `<textarea>` the browser build focuses while a text field wants text, so IME composition, mobile keyboards and paste events reach the engine.

## UI

**UI Node**:
An Entity that is part of a UI tree: it has a parent, ordered children and a rect.
_Avoid_: Control (except when quoting Godot), element, view

**UI Root**:
The top of one UI tree drawn to one target: the screen, an embedded Window, an offscreen texture or a world-space panel.
_Avoid_: Canvas, viewport (except when quoting Godot)

**Widget**:
A UI Node with the Components of a Widget Kind, such as a button or a tree view.
_Avoid_: Control, gadget

**Widget Kind**:
A named bundle of Components (and the Systems keyed by them) that makes a UI Node behave as one kind of Widget.
_Avoid_: Widget class, widget type

**Part**:
A UI Node that belongs to another Widget's inside (the scroll bars of a scroll container), not arranged by its parent but reachable and styleable.
_Avoid_: Internal child, sub-control

**Placement**:
How a UI Node positions itself in its parent: anchors, offsets, grow direction, size flags, stretch ratio, minimum and maximum size.
_Avoid_: Layout params, constraints

**Arranger**:
The Component that makes a UI Node lay out its children by one fixed algorithm (box, grid, flow, split, …).
_Avoid_: Container (except when quoting Godot), layout manager

**Window**:
A UI Root drawn as an overlay above the screen and other Windows: a dialog, popup, menu or tooltip. Always embedded in the engine's surface.
_Avoid_: Subwindow, native window

**Popup**:
A Window that closes itself when the user cancels or interacts outside it.

**Focus Owner**:
The UI Node that receives key events in a Window.
_Avoid_: Active widget, key focus

**Hover Chain**:
The UI Node under the pointer and the ancestors that count as hovered with it.

**Pointer Capture**:
The UI Node that keeps receiving a pointer's events from a press until the last button is released.
_Avoid_: Mouse focus, grab

**Mouse Filter**:
A UI Node's rule for pointer events: stop them, pass them on to its parent, or ignore them.

**Shortcut**:
An Entity holding key chords that trigger a Widget wherever the Focus Owner allows it.

**Drag Payload**:
The typed data a drag carries from its source to a drop target.

**Theme**:
An Entity holding styling items (colours, constants, fonts, font sizes, icons, Style Boxes) keyed by Theme Type and item name.
_Avoid_: Skin, stylesheet

**Theme Type**:
The name a Widget's styling items are looked up under (`Button`), with a chain of more general types behind it.

**Variation**:
A Theme Type declared as a variant of another, used by Widgets that want a different look of the same kind (`FlatButton`).

**Style Box**:
An Entity describing a styled rectangle (flat with corners, borders and shadow; nine-patch texture; line; empty) and its content margins.
_Avoid_: Panel style, border image

**UI Primitive**:
One fixed-size drawing instance (box, glyph, image, triangle, …) in the UI's GPU pool.
_Avoid_: Draw command, quad

**Glyph Atlas**:
A texture page holding rasterized glyphs (coverage, colour or MSDF) that text is drawn from.
_Avoid_: Font texture, glyph cache
