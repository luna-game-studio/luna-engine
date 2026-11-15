+++
id = "luna_platform_step"
summary = "Runs one frame `dt` seconds after the last without a window."
+++

Runs one frame `dt` seconds after the last without a window: hands the advanced frame clock to `luna.platform`, which applies simulated input and updates the input actions, and runs the schedule.

## Params

- `app`: The App.
- `dt`: Seconds the frame advances.
