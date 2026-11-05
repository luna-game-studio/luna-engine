// Velocity from the position change, collision response against the vertex's contact plane, and
// velocity limits. Needs `collision_planes`, `collision_shapes` and `iteration`.

struct PositionAndVelocity {
    pos: HairPosition,
    vel: HairVelocity,
}

fn apply_collision_and_update_velocity(vtx: u32, pos_in: HairPosition, previous: HairPosition, material: HairMaterial, strand_fraction: f32) -> PositionAndVelocity {
    var pos = pos_in;
    var vel: HairVelocity;
    vel.velocity = (pos.position - previous.position) / ctx.delta_time;
    vel.angular_velocity = ctx.two_div_delta_time * quat_mul_quat(pos.rotation, quat_conjugate(previous.rotation)).xyz;

    if (material.enable_collision != 0u) {
        // Closest point on the collision plane
        let plane = collision_planes[vtx];
        let distance_to_plane = plane_signed_distance(plane.plane, pos.position);
        let contact_normal = plane.plane.xyz;
        let point_on_plane = pos.position - distance_to_plane * contact_normal;

        // How far the plane moved this step
        let shape = collision_shapes[plane.shape_index];
        let plane_velocity = shape.linear_velocity + cross(shape.angular_velocity, point_on_plane - shape.center_of_mass);
        let plane_movement = dot(plane_velocity, contact_normal) * iteration.accumulated_delta_time;

        let projected_distance = -distance_to_plane + plane_movement + gradient_sample(material.hair_radius, strand_fraction);
        if (projected_distance > 0.0) {
            // Resolve penetration
            pos.position += contact_normal * projected_distance;

            // Only change the velocity when approaching
            let v_relative = vel.velocity - plane_velocity;
            let v_relative_dot_normal = dot(contact_normal, v_relative);
            if (v_relative_dot_normal < 0.0) {
                // Normal and tangential velocity
                let v_normal = contact_normal * v_relative_dot_normal;
                let v_tangential = v_relative - v_normal;
                let v_tangential_length = length(v_tangential);

                // Friction removes tangential velocity in proportion to the penetration depth
                if (v_tangential_length > 0.0) {
                    vel.velocity -= v_tangential * min(material.friction * projected_distance / (v_tangential_length * ctx.delta_time), 1.0);
                }

                // No restitution
                vel.velocity -= v_normal;
            }
        }
    }
    return PositionAndVelocity(pos, vel);
}

fn limit_velocity(vel_in: HairVelocity, material: HairMaterial) -> HairVelocity {
    var vel = vel_in;
    let linear_velocity_sq = dot(vel.velocity, vel.velocity);
    if (linear_velocity_sq > material.max_linear_velocity_sq) {
        vel.velocity *= sqrt(material.max_linear_velocity_sq / linear_velocity_sq);
    }
    let angular_velocity_sq = dot(vel.angular_velocity, vel.angular_velocity);
    if (angular_velocity_sq > material.max_angular_velocity_sq) {
        vel.angular_velocity *= sqrt(material.max_angular_velocity_sq / angular_velocity_sq);
    }
    return vel;
}
