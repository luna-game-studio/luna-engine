+++
id = "luna-platform-module::GamepadState"
summary = "Gamepads 0 to 3 on the `luna.platform` singleton: `connected` bit per pad, held buttons per pad (bit `GamepadButton as u32`)."
+++

Gamepads 0 to 3 on the `luna.platform` singleton: `connected` bit per pad, held buttons per pad (bit `GamepadButton as u32`), and six axes per pad at `pad * 6 + axis`.
