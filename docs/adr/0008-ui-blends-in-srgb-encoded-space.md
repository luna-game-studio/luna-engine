# UI blends in sRGB-encoded space on an encoded frame output

The UI pass blends in sRGB-encoded space, as Godot does without HDR 2D and as UI design tools do, so theme colours and alpha gradients look as authored. To blend directly onto the frame, the renderer's persistent output changes from `Rgba8UnormSrgb` (hardware encode, linear blending) to `Rgba8Unorm` holding encoded values: tonemap encodes in its shader, `present` decodes for sRGB surfaces, the debug overlay blends in encoded space, and screenshot bytes keep their meaning. A UI root can opt into a linear `Rgba16Float` target that is encoded when composited (Godot's `use_hdr_2d`).

## Considered options

- **Linear blending into the `-Srgb` target**: rejected. Semi-transparent UI and anti-aliased text would look different from every reference (Godot, browsers, design tools).
- **A separate UI target composited in `present`**: rejected. Godot's add, subtract and multiply canvas blend modes must blend with the scene itself, and the extra full-screen target costs memory and a pass.

## Consequences

- Offscreen UI targets hold encoded colours and can be used directly as material textures, because materials already decode base colour in the shader.
