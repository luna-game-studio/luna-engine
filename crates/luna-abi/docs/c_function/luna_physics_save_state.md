+++
id = "luna_physics_save_state"
summary = "Saves the simulation state (bodies, contact cache, gravity and hair) into `out`."
+++

Saves the simulation state (every body's pose, velocity and sleep state, the contact cache, the gravity and the running state of every hair, read back from the GPU and waited for) into `out`; free it with `luna_buf_free`.

## Params

- `app`: The App.
- `out`: Receives the result.
