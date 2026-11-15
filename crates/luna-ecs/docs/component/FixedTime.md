+++
id = "luna-ecs::FixedTime"
summary = "The fixed-step clock on the `luna.core` singleton."
+++

The fixed-step clock on the `luna.core` singleton. Each run adds `Time.delta` to `accumulator` and runs the `Fixed` stage `floor(accumulator / dt)` times, at most `max_steps_per_frame`; the steps beyond that are dropped and counted in `dropped`. Without a `Time` component the `Fixed` stage runs exactly once per run. `step` counts the steps run (during the `Fixed` stage: the one running), `alpha` is `accumulator / dt` after the `Fixed` stage ran, `resimulating` is set while a rollback re-runs steps (events sent meanwhile carry it) and `paused` stops steps and accumulation.
