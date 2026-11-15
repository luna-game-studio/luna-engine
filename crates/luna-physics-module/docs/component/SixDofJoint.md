+++
id = "luna-physics-module::SixDofJoint"
summary = "Settings of a six DOF joint."
+++

Settings of a six DOF joint. Per-axis arrays run translation X, Y, Z, rotation X, Y, Z; a limit min above its max fixes the axis, `-f32::MAX..f32::MAX` frees it. Springs and motors are pairs per axis (translation limit springs for X, Y, Z only). Inputs: `motor_state` per axis and the targets in constraint space.
