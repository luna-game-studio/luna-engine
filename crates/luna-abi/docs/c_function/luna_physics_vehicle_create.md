+++
id = "luna_physics_vehicle_create"
summary = "Spawns a vehicle with the settings of `physics.vehicle.create` (JSON with `kind`: car, motorcycle or tank) and writes its (chassis) entity."
+++

## Params

- `app`: The App.
- `settings`: Settings JSON, the object of the matching capability.
- `settings_len`: Length of `settings` in bytes.
- `out_entity`: Receives the entity id.
