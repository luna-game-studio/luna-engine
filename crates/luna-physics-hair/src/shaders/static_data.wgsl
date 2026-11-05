// Readers of the settings' read-only data, packed in one buffer of words (`static_data`, declared
// by the kernel) at the offsets in the context.

fn is_vertex_fixed(vtx: u32) -> bool {
    return (static_data[ctx.static_offsets0.x + (vtx >> 5u)] & (1u << (vtx & 31u))) != 0u;
}

fn vertex_inv_mass(vtx: u32) -> f32 {
    return select(1.0, 0.0, is_vertex_fixed(vtx));
}

// 8 bit fractions, 4 per word
fn vertex_strand_fraction(vtx: u32) -> f32 {
    return f32((static_data[ctx.static_offsets0.y + (vtx >> 2u)] >> ((vtx & 3u) << 3u)) & 0xffu) * (1.0 / 255.0);
}

fn strand_vertex_count(strand: u32) -> u32 {
    return (static_data[ctx.static_offsets0.z + (strand >> 2u)] >> ((strand & 3u) << 3u)) & 0xffu;
}

fn strand_material_index(strand: u32) -> u32 {
    return (static_data[ctx.static_offsets0.w + (strand >> 2u)] >> ((strand & 3u) << 3u)) & 0xffu;
}

fn initial_position(vtx: u32) -> vec3f {
    let o = ctx.static_offsets1.x + 3u * vtx;
    return vec3f(bitcast<f32>(static_data[o]), bitcast<f32>(static_data[o + 1u]), bitcast<f32>(static_data[o + 2u]));
}

// Compressed quaternion
fn initial_bishop(vtx: u32) -> u32 {
    return static_data[ctx.static_offsets1.y + vtx];
}

// Compressed quaternion
fn rest_omega0(vtx: u32) -> u32 {
    return static_data[ctx.static_offsets1.z + vtx];
}

fn initial_length(vtx: u32) -> f32 {
    return bitcast<f32>(static_data[ctx.static_offsets1.w + vtx]);
}

fn neutral_density(cell: u32) -> f32 {
    return bitcast<f32>(static_data[ctx.static_offsets2.x + cell]);
}
