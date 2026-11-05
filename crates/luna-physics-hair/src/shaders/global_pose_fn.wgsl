// Pulls a vertex towards its neutral (global) pose, which itself follows the skinned root.
fn apply_global_pose(pos_in: HairPosition, rest_position: vec3f, rest_orientation: vec4f, transform: HairGlobalPoseTransform, material: HairMaterial, strand_fraction: f32) -> HairPosition {
    var pos = pos_in;

    // Lerp between the stored global pose and the global pose skinned to the scalp
    let skin_factor = gradient_sample(material.skin_global_pose, strand_fraction);
    var in_position = rest_position;
    in_position += skin_factor * (transform.position + quat_mul_vec3(transform.rotation, in_position) - in_position);
    var in_rotation = rest_orientation;
    in_rotation += skin_factor * (quat_mul_quat(transform.rotation, in_rotation) - in_rotation);

    // Lerp between the simulated and the skinned pose
    let pose_factor = gradient_sample(material.global_pose, strand_fraction);
    pos.position += pose_factor * (in_position - pos.position);
    pos.rotation += pose_factor * (in_rotation - pos.rotation);
    pos.rotation = normalize(pos.rotation);
    return pos;
}
