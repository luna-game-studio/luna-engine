+++
id = "luna-physics-module::RagdollInput"
summary = "How a ragdoll follows the pose in its `RAGDOLL_POSE_BLOB`: off, teleported once, kinematic every step, or by joint motors."
+++

How a ragdoll is driven to the pose in its `RAGDOLL_POSE_BLOB`: `drive` is `RagdollInput::OFF` (motors off), `RagdollInput::TELEPORT` (put the bodies there once per write), `RagdollInput::KINEMATIC` (move them there every step) or `RagdollInput::MOTORS` (drive the joint motors to it). Each write applies it again.
