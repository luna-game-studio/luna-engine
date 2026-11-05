// Grid forces and explicit integration. Needs `grid` (cells of velocity xyz and density w) and the
// static data.

fn delta_density(cell: u32) -> f32 {
    return grid[cell].w - neutral_density(cell);
}

fn apply_grid(pos: HairPosition, vel_in: HairVelocity, material: HairMaterial, strand_fraction: f32) -> HairVelocity {
    var vel = vel_in;
    if (material.enable_grid == 0u) {
        return vel;
    }

    let loc = grid_position_to_index_and_fraction(pos.position);
    let ma = loc.fraction;
    let a = vec3f(1.0) - ma;

    // Average velocity at the vertex (trilinear)
    let stride = ctx.grid_stride;
    let adr_000 = grid_index_to_buffer_index(loc.index);
    let adr_100 = adr_000 + 1u;
    let adr_010 = adr_000 + stride.y;
    let adr_110 = adr_010 + 1u;
    var velocity = grid[adr_000].xyz * (a.x * a.y * a.z);
    velocity += grid[adr_100].xyz * (ma.x * a.y * a.z);
    velocity += grid[adr_010].xyz * (a.x * ma.y * a.z);
    velocity += grid[adr_110].xyz * (ma.x * ma.y * a.z);
    velocity += grid[adr_000 + stride.z].xyz * (a.x * a.y * ma.z);
    velocity += grid[adr_100 + stride.z].xyz * (ma.x * a.y * ma.z);
    velocity += grid[adr_010 + stride.z].xyz * (a.x * ma.y * ma.z);
    velocity += grid[adr_110 + stride.z].xyz * (ma.x * ma.y * ma.z);

    // Drive towards the average velocity of the cell
    vel.velocity += gradient_sample(material.grid_velocity_factor, strand_fraction) * (velocity - vel.velocity);

    // Force down the density gradient towards the neutral density
    let dd000 = delta_density(adr_000);
    let dd100 = delta_density(adr_100);
    let dd010 = delta_density(adr_010);
    let dd110 = delta_density(adr_110);
    let dd001 = delta_density(adr_000 + stride.z);
    let dd101 = delta_density(adr_100 + stride.z);
    let dd011 = delta_density(adr_010 + stride.z);
    let dd111 = delta_density(adr_110 + stride.z);

    let force = vec3f(
        a.y * a.z * (dd000 - dd100)
            + ma.y * a.z * (dd010 - dd110)
            + a.y * ma.z * (dd001 - dd101)
            + ma.y * ma.z * (dd011 - dd111),

        a.x * a.z * (dd000 - dd010)
            + ma.x * a.z * (dd100 - dd110)
            + a.x * ma.z * (dd001 - dd011)
            + ma.x * ma.z * (dd101 - dd111),

        a.x * a.y * (dd000 - dd001)
            + ma.x * a.y * (dd100 - dd101)
            + a.x * ma.y * (dd010 - dd011)
            + ma.x * ma.y * (dd110 - dd111));

    // Mass is 1
    vel.velocity += material.grid_density_force_factor * force * ctx.delta_time;
    return vel;
}

fn integrate(pos_in: HairPosition, vel_in: HairVelocity, material: HairMaterial, strand_fraction: f32) -> HairPosition {
    var pos = pos_in;
    var vel = vel_in;

    // Gravity
    vel.velocity += ctx.sub_step_gravity * gradient_sample(material.gravity_factor, strand_fraction);

    // Damping
    vel.velocity *= material.exp_linear_damping_delta_time;
    vel.angular_velocity *= material.exp_angular_damping_delta_time;

    // Position
    pos.position += vel.velocity * ctx.delta_time;

    // Rotation
    let rotation = pos.rotation;
    let delta_rotation = ctx.half_delta_time * quat_imaginary_mul_quat(vel.angular_velocity, rotation);
    pos.rotation = normalize(rotation + delta_rotation);
    return pos;
}
