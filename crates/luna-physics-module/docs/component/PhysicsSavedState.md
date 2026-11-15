+++
id = "luna-physics-module::PhysicsSavedState"
summary = "A state saved by `physics.state.save` under a name: a child entity of the `luna.physics` singleton holding the state as the blob `luna-physics-module::state`."
+++

A state saved by `physics.state.save` under a name: a child entity of the `luna.physics` singleton holding the state as the blob `luna-physics-module::state` (and, with grooms, their states as `luna-physics-module::hair_state`). `name` is the name's symbol. Saving again under a name replaces its blob; `physics.state.restore` rolls the simulation back to it. Being Registry data, named states survive disabling the module and travel in Registry snapshots; the same blob sits on the singleton while the module is disabled, and after `physics.state.save` until the next step, so a Registry snapshot taken then continues bit for bit once restored.
