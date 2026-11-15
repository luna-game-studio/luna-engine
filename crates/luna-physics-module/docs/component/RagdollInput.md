+++
id = "luna-physics-module::RagdollInput"
summary = "How a ragdoll follows the pose in its blob `luna-physics-module::ragdoll_pose`: off, teleported once, kinematic every step, or by joint motors."
+++

How a ragdoll is driven to the pose in its blob `luna-physics-module::ragdoll_pose`: `drive` is 0 (motors off), 1 (put the bodies there once per write), 2 (move them there every step) or 3 (drive the joint motors to it). Each write applies it again.
