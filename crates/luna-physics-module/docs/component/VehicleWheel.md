+++
id = "luna-physics-module::VehicleWheel"
summary = "A wheel of the vehicle on its parent entity."
+++

A wheel of the vehicle on its parent entity. Where it attaches (`position`, chassis space), the suspension (direction, force point, lengths, spring mode and `[frequency or stiffness, damping]`), steering axis, the wheel's own up and forward, its radius and width (m). Car and motorcycle wheels: inertia, damping, steering, brake and hand brake torque. Tank wheels: the track's friction. `side` is 0 left, 1 right (a tank's track); `differential` and `anti_roll_bar` name the differential and anti-roll bar the wheel belongs to (0 none); `driven` marks the wheel that drives a tank's track (else its last wheel).
