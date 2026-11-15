+++
id = "luna-ui::UiJoystickState"
summary = "A virtual joystick's state, written by `luna.ui`: the finger driving it, the base's and the tip's centres and the resting centre (in the node's rect space)."
+++

A virtual joystick's state, written by `luna.ui`: the finger driving it, the base's and the tip's centres and the resting centre (in the node's rect space), the input vector (scaled past the dead zone, length up to 1) and the raw one (the tip's offset over the clamp radius), and whether it is pressed, gives input, has moved since the press and went back into the dead zone after giving input.
